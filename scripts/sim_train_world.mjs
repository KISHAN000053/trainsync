#!/usr/bin/env node
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import assert from 'node:assert/strict';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const HTML_PATH = path.join(ROOT, 'web', 'index.html');

// Assumed Bluetooth A2DP latencies for modeling, not physical measurements (ms)
const HOST_BT_LATENCY_MS = 185;
const FRIEND_BT_LATENCY_MS = 205;

const html = fs.readFileSync(HTML_PATH, 'utf8');
let seed = 0x42cafe99;
function jitterRandom() {
  seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
  return seed / 0x100000000;
}

function spawnHost(token, totalFrames, waitClients) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      'cargo',
      ['run', '--quiet', '--example', 'sim_host', '--', token, String(totalFrames), String(waitClients)],
      { cwd: path.join(ROOT, 'rust'), stdio: ['pipe', 'pipe', 'inherit'] }
    );
    const rl = readline.createInterface({ input: child.stdout });
    let resolved = false;

    rl.on('line', (line) => {
      if (line.startsWith('SIM_READY ')) {
        const mPort = line.match(/port=(\d+)/);
        const mTok = line.match(/token=(\S+)/);
        if (mPort && mTok && !resolved) {
          resolved = true;
          resolve({ child, port: Number(mPort[1]), token: mTok[1], rl });
        }
      }
    });

    child.on('error', reject);
    child.on('exit', (code) => {
      if (!resolved) reject(new Error(`sim_host exited early (${code})`));
    });
  });
}

/**
 * Simulates a Friend Phone running the UPDATED web/index.html clock-anchored engine + Buds B
 * over a realistic FIFO TCP Wi-Fi Hotspot link (ordered delivery, jitter, interference stall).
 */
class VirtualFriendPhone {
  constructor({ name, port, token, baseRttMs, jitterMs, spikeAtFrame, spikeDurationMs, targetBufferMs, lipSyncOffsetMs, btLatencyMs, crystalDriftRatio = 1.0 }) {
    this.name = name;
    this.port = port;
    this.token = token;
    this.baseRttMs = baseRttMs;
    this.jitterMs = jitterMs;
    this.spikeAtFrame = spikeAtFrame;
    this.spikeDurationMs = spikeDurationMs;
    this.targetBufferMs = targetBufferMs;
    this.lipSyncOffsetMs = lipSyncOffsetMs;
    this.btLatencyMs = btLatencyMs;
    this.crystalDriftRatio = crystalDriftRatio;

    this.clockOffsetMs = null;
    this.bestRttMs = Infinity;
    this.rttMs = null;
    this.emaSkewSec = 0;
    this.audioClockBasePerf = null;
    this.nextPlayTimeSec = 0;
    this.lastSeq = null;
    this.lastDeliverAtPerf = 0;

    this.framesReceived = 0;
    this.underruns = 0;
    this.droppedFrames = 0;
    this.earArrivalErrorsMs = [];
    this.ws = null;
    this.closed = false;
  }

  nowSec() {
    if (this.audioClockBasePerf === null) this.audioClockBasePerf = performance.now();
    // Include simulated hardware audio crystal drift (e.g. +50 ppm)
    return ((performance.now() - this.audioClockBasePerf) * this.crystalDriftRatio) / 1000;
  }

  effectiveTargetSec() {
    return Math.max(0.015, (this.targetBufferMs + this.lipSyncOffsetMs) / 1000);
  }

  connect() {
    return new Promise((resolve, reject) => {
      const ws = new WebSocket(`ws://127.0.0.1:${this.port}/ws?t=${encodeURIComponent(this.token)}`);
      ws.binaryType = 'arraybuffer';
      this.ws = ws;

      ws.onopen = () => {
        this.sendPing();
        this.pingTimer = setInterval(() => this.sendPing(), 1500);
        resolve();
      };
      ws.onerror = (e) => reject(e);
      ws.onmessage = (ev) => {
        if (typeof ev.data === 'string') {
          const msg = JSON.parse(ev.data);
          if (msg.type === 'hello' && this.clockOffsetMs === null) {
            this.clockOffsetMs = msg.serverNowMs - performance.now();
          }
          return;
        }
        const buf = ev.data;
        const dv = new DataView(buf);
        const type = dv.getUint8(0);

        // Monotonic FIFO TCP delivery: packets never reorder, but stall & burst on interference!
        const nowPerf = performance.now();
        let propMs = this.baseRttMs / 2 + jitterRandom() * this.jitterMs;
        if (type === 0x01) {
          const seq = dv.getUint32(1, true);
          if (this.spikeAtFrame && seq === this.spikeAtFrame) {
            this.stallUntilPerf = nowPerf + this.spikeDurationMs;
          }
        }
        let deliverPerf = Math.max(nowPerf + propMs, this.stallUntilPerf || 0, this.lastDeliverAtPerf + 0.05);
        this.lastDeliverAtPerf = deliverPerf;
        const delayMs = Math.max(0, deliverPerf - nowPerf);

        setTimeout(() => {
          if (!this.closed) this.handlePacket(dv, buf.byteLength);
        }, delayMs);
      };
    });
  }

  sendPing() {
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) return;
    const buf = new ArrayBuffer(9);
    const dv = new DataView(buf);
    dv.setUint8(0, 0x02);
    dv.setBigUint64(1, BigInt(Math.round(performance.now())), true);
    // Model outbound propagation too; this is still a scheduler model,
    // not an actual shaped TCP connection or physical Bluetooth measurement.
    setTimeout(() => {
      if (!this.closed && this.ws?.readyState === WebSocket.OPEN) this.ws.send(buf);
    }, this.baseRttMs / 2);
  }

  handlePacket(dv, byteLength) {
    const type = dv.getUint8(0);
    if (type === 0x03 && byteLength >= 17) {
      const clientTs = Number(dv.getBigUint64(1, true));
      const serverNow = Number(dv.getBigUint64(9, true));
      const rtt = Math.max(0, Math.round(performance.now()) - clientTs);
      this.rttMs = this.rttMs === null ? rtt : Math.round(this.rttMs * 0.65 + rtt * 0.35);
      const sampleOffset = serverNow - (clientTs + rtt / 2);
      if (this.clockOffsetMs === null || rtt <= this.bestRttMs + 6) {
        this.bestRttMs = Math.min(this.bestRttMs, rtt);
        this.clockOffsetMs = this.clockOffsetMs === null ? sampleOffset : this.clockOffsetMs * 0.7 + sampleOffset * 0.3;
      }
      return;
    }

    if (type === 0x01 && byteLength >= 18) {
      const seq = dv.getUint32(1, true);
      const hostTsMs = Number(dv.getBigUint64(5, true));
      const sampleRate = dv.getUint32(13, true);
      const channels = dv.getUint8(17);
      const frameCount = Math.floor((byteLength - 18) / (channels * 2));
      if (this.lastSeq !== null && seq <= this.lastSeq && this.lastSeq - seq < 1000) return;
      this.lastSeq = seq;
      this.framesReceived++;

      const now = this.nowSec();
      const perfNowMs = performance.now();
      const targetBufferSec = this.effectiveTargetSec();
      const chunkDurSec = frameCount / sampleRate;

      // Exact clock-anchored scheduler from updated web/index.html
      let desiredPlayTimeSec = null;
      if (hostTsMs > 0 && this.clockOffsetMs !== null) {
        const localHostEmitPerfMs = hostTsMs - this.clockOffsetMs;
        const ageSec = (perfNowMs - localHostEmitPerfMs) / 1000;
        if (!Number.isFinite(ageSec) || ageSec < -0.25 || ageSec > targetBufferSec + 0.025) {
          this.droppedFrames++;
          return;
        }
        desiredPlayTimeSec = now + (targetBufferSec - ageSec);
      }

      if (this.nextPlayTimeSec === 0 || this.nextPlayTimeSec < now) {
        if (this.nextPlayTimeSec !== 0) this.underruns++;
        this.nextPlayTimeSec =
          desiredPlayTimeSec !== null
            ? Math.max(now + 0.012, desiredPlayTimeSec)
            : now + targetBufferSec;
        this.emaSkewSec = 0;
      } else if (desiredPlayTimeSec !== null) {
        const skewSec = this.nextPlayTimeSec - desiredPlayTimeSec;
        this.emaSkewSec = this.emaSkewSec * 0.9 + skewSec * 0.1;
        if (skewSec > 0.035 || this.emaSkewSec > 0.015) {
          this.droppedFrames++;
          this.emaSkewSec *= 0.5;
          return;
        } else if (skewSec < -0.035 || this.emaSkewSec < -0.015) {
          this.nextPlayTimeSec = Math.max(this.nextPlayTimeSec + 0.008, desiredPlayTimeSec);
          this.emaSkewSec *= 0.5;
        }
      }

      const startAtSec = this.nextPlayTimeSec;
      this.nextPlayTimeSec = startAtSec + chunkDurSec;

      const scheduledPerfMs = this.audioClockBasePerf + startAtSec * 1000 / this.crystalDriftRatio;
      const estimatedHostSchedMs = scheduledPerfMs + (this.clockOffsetMs ?? 0);
      const friendEarHostClockMs = estimatedHostSchedMs + this.btLatencyMs;
      const hostEarHostClockMs = hostTsMs + HOST_BT_LATENCY_MS;
      const earSkewMs = friendEarHostClockMs - hostEarHostClockMs;
      this.earArrivalErrorsMs.push({ seq, earSkewMs });
    }
  }

  close() {
    this.closed = true;
    clearInterval(this.pingTimer);
    if (this.ws) this.ws.close();
  }
}

async function run() {
  console.log('=== Virtual Train Simulation v2 (Clock-Anchored Sync + 2 Phones + 2 Buds) ===');
  console.log(`Host Buds A A2DP: ${HOST_BT_LATENCY_MS}ms | Friend Buds B A2DP: ${FRIEND_BT_LATENCY_MS}ms`);
  console.log(`HTML uses clock-anchored hostTsMs? ${html.includes('localHostEmitPerfMs') ? 'YES' : 'NO'}`);

  const totalFrames = 450; // 4.5s
  const host = await spawnHost('TRAINSIM', totalFrames, 2);

  // Friend B: Default Hotspot 60ms, 0ms lip-sync offset, 150ms coach stall at frame 180
  const phoneB = new VirtualFriendPhone({
    name: 'FriendPhone_B_Default(60ms, offset=0ms)',
    port: host.port,
    token: host.token,
    baseRttMs: 6,
    jitterMs: 4,
    spikeAtFrame: 180,
    spikeDurationMs: 150,
    targetBufferMs: 60,
    lipSyncOffsetMs: 0,
    btLatencyMs: FRIEND_BT_LATENCY_MS,
    crystalDriftRatio: 1.0005, // exaggerated 500ppm drift test
  });

  // Friend C: Default Hotspot 60ms + user nudged -50ms to match Buds B (205ms) to Buds A (185ms)
  const phoneC = new VirtualFriendPhone({
    name: 'FriendPhone_C_Trimmed(60ms, offset=-50ms)',
    port: host.port,
    token: host.token,
    baseRttMs: 8,
    jitterMs: 5,
    spikeAtFrame: 260,
    spikeDurationMs: 160,
    targetBufferMs: 60,
    lipSyncOffsetMs: -50,
    btLatencyMs: FRIEND_BT_LATENCY_MS,
  });

  try {
  await Promise.all([phoneB.connect(), phoneC.connect()]);

  // Test HTTP /check endpoint (invalid vs valid token) as well
  const badCheck = await fetch(`http://127.0.0.1:${host.port}/check?t=BAD`);
  const okCheck = await fetch(`http://127.0.0.1:${host.port}/check?t=${host.token}`);
  console.log(`Auth probe: /check?t=BAD -> ${badCheck.status}, /check?t=${host.token} -> ${okCheck.status}`);

  assert.equal(badCheck.status, 403);
  assert.equal(okCheck.status, 200);
  await new Promise((r) => setTimeout(r, 5200));

  for (const p of [phoneB, phoneC]) {
    const skews = p.earArrivalErrorsMs.map((e) => e.earSkewMs);
    const early = skews.slice(0, 50);
    const late = skews.slice(-50);
    const avg = (arr) => arr.reduce((a, b) => a + b, 0) / Math.max(1, arr.length);
    const min = Math.min(...skews);
    const max = Math.max(...skews);
    console.log(`\n[${p.name}]`);
    console.log(`  Frames played: ${skews.length}/${p.framesReceived}, Underruns: ${p.underruns}, Stale/Drift Dropped: ${p.droppedFrames}`);
    console.log(`  Ear skew vs Host Buds A (early avg): ${avg(early).toFixed(1)} ms`);
    console.log(`  Ear skew vs Host Buds A (after spike avg): ${avg(late).toFixed(1)} ms`);
    console.log(`  Ear skew range: [${min.toFixed(1)} ms .. ${max.toFixed(1)} ms], Recovery drift delta: ${(avg(late) - avg(early)).toFixed(1)} ms`);
    assert(p.framesReceived >= totalFrames * 0.9, p.name + ' insufficient packets');
    assert(skews.length >= p.framesReceived * 0.85, p.name + ' excessive drop');
    assert(Number.isFinite(min) && Number.isFinite(max), p.name + ' invalid skew');
    assert(Math.abs(avg(late) - avg(early)) < 80, p.name + ' did not recover after stall');
  }
  console.log('Modeled recovery gates passed (not physical latency verification).');
  } finally {
    phoneB.close();
    phoneC.close();
    host.child.stdin.end('\n');
    host.child.kill();
  }
}

run().catch((e) => {
  console.error(e);
  process.exit(1);
});
