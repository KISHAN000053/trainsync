#!/usr/bin/env node
// Actual receiver script, fake DOM/audio/socket and deterministic timers; no network or hardware.
import fs from 'node:fs';
import vm from 'node:vm';
import assert from 'node:assert/strict';
const html=fs.readFileSync('web/index.html','utf8');
const script=html.split('<script>')[1].split('</script>')[0].replace('    })();','    globalThis.test = {state,connectWebSocket,leaveAudio};\n    })();');
let now=0, id=0;
const timers=new Map(), elements=new Map(), sockets=[];
function timer(f,delay,repeat){const n=++id;timers.set(n,{f,at:now+delay,delay,repeat});return n;}
function advance(ms){const end=now+ms;while(true){const due=[...timers].filter(([,t])=>t.at<=end).sort((a,b)=>a[1].at-b[1].at)[0];if(!due)break;const [n,t]=due;now=t.at;if(t.repeat)t.at+=t.delay;else timers.delete(n);t.f()}now=end;}
function el(name){if(!elements.has(name))elements.set(name,{style:{},classList:{toggle(){}},addEventListener(){},setAttribute(){},focus(){},textContent:''});return elements.get(name)}
class FakeSocket {
 static CONNECTING=0;static OPEN=1;static CLOSED=3;
 constructor(){this.readyState=0;sockets.push(this)}
 open(){this.readyState=1;this.onopen?.()}
 send(buf){this.ping=new DataView(buf).getBigUint64(1,true)}
 message(buf){this.onmessage?.({data:buf})}
 close(){this.readyState=3;/* deliberately no close event: watchdog must not rely on it */}
}
const context={console,ArrayBuffer,DataView,BigInt,Float32Array,WebSocket:FakeSocket,URLSearchParams,location:{search:'?t=TEST',host:'fixture',protocol:'http:'},navigator:{},document:{getElementById:el,querySelectorAll:()=>[],addEventListener(){}},localStorage:{getItem:()=>null},performance:{now:()=>now},setInterval:(f,d)=>timer(f,d,true),clearInterval:n=>timers.delete(n),setTimeout:(f,d)=>timer(f,d,false),clearTimeout:n=>timers.delete(n)};
vm.runInNewContext(script,context);
const {state,connectWebSocket,leaveAudio}=context.test;
state.joined=true;state.gainNode={gain:{setTargetAtTime(){}}};state.audioCtx={state:'running',sampleRate:48000,get currentTime(){return now/1000},createBuffer:(c,n,r)=>({getChannelData:()=>new Float32Array(n)}),createBufferSource:()=>({connect(){},start(){},stop(){},disconnect(){}})};
const status=()=>el('statusText').textContent, hint=()=>el('heroHint').textContent;
function pong(ws, valid=true){const b=new ArrayBuffer(17),d=new DataView(b);d.setUint8(0,3);d.setBigUint64(1,ws.ping+(valid?0n:1n),true);d.setBigUint64(9,BigInt(1700000000000+now),true);ws.message(b)}
function audio(ws,seq,emitOffsetMs=0){const b=new ArrayBuffer(18+160),d=new DataView(b);d.setUint8(0,1);d.setUint32(1,seq,true);d.setBigUint64(5,BigInt(1700000000000+now+emitOffsetMs),true);d.setUint32(13,8000,true);d.setUint8(17,1);ws.message(b)}
connectWebSocket();const never=sockets.at(-1);advance(8500);assert.equal(never.readyState,3);assert.equal(status(),'Connecting');advance(800);const ws=sockets.at(-1);assert.notEqual(ws,never);ws.open();assert.equal(status(),'Connecting');audio(ws,1);assert.equal(status(),'Connecting');pong(ws,false);assert.equal(status(),'Connecting');pong(ws);assert.equal(status(),'Live Synced');
// Host alive, source idle: no false live or reconnect; fresh audio recovers.
for(let i=0;i<3;i++){advance(1500);pong(ws);}assert.equal(status(),'Connecting');assert.match(hint(),/waiting for audio/);assert.equal(sockets.at(-1),ws);audio(ws,2);assert.equal(status(),'Live Synced');
// Half-open blackhole: even an OPEN socket with no closing event is abandoned.
advance(8500);assert.equal(ws.readyState,3);assert.equal(status(),'Connecting');advance(800);const current=sockets.at(-1);current.open();assert.equal(status(),'Connecting');pong(current);assert.match(hint(),/waiting for audio/);
// Fresh clock but no queued audio: moderately future/stale frames must not
// schedule playback or count as live, even when below the hard queue cap.
for (const [seq,offset] of [[0xfffffffc,-500],[0xfffffffd,300]]) {
  const scheduled=state.activeSources.size, drops=state.droppedFrames;
  audio(current,seq,offset);
  assert.equal(state.activeSources.size,scheduled);
  assert.equal(state.droppedFrames,drops+1);
  assert.equal(state.lastAudioMs,null);
  assert.equal(status(),'Connecting');
}
// Real u32 sequence wrap must remain monotonic; duplicate and older frames
// must not change accounting or schedule playback, even with fresh timestamps.
for(const seq of [0xfffffffe,0xffffffff,0,1]){
  const frames=state.framesReceived, scheduled=state.activeSources.size;
  audio(current,seq);
  assert.equal(state.lastSeq,seq);
  assert.equal(state.framesReceived,frames+1);
  assert.equal(state.activeSources.size,scheduled+1);
}
assert.equal(status(),'Live Synced');
const accepted=[state.lastSeq,state.framesReceived,state.droppedFrames,state.activeSources.size,state.lastAudioMs];
for (const seq of [1,0,0xffffffff]){
  audio(current,seq);
  assert.deepEqual([state.lastSeq,state.framesReceived,state.droppedFrames,state.activeSources.size,state.lastAudioMs],accepted);
}
leaveAudio();assert.equal(status(),'Disconnected');assert.equal(timers.size,0);const count=sockets.length;advance(20000);assert.equal(sockets.length,count);console.log('Listener liveness: never-open, clock-first/audio-first, invalid pong, idle recovery, half-open, stale/future timestamp, sequence wrap/replay, leave timer cleanup passed');
