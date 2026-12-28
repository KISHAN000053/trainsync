#!/usr/bin/env node
import fs from 'node:fs';
import assert from 'node:assert/strict';
const html=fs.readFileSync('web/index.html','utf8');
// Reuse the actual listener's functions, not a second implementation.
function source(name,next) {
  const start=html.indexOf('      function '+name+'(');
  const end=html.indexOf(next,start);
  assert(start>=0 && end>start,name);
  return html.slice(start,end);
}
const code = [
  source('readU64LE','      function writeU64LE'),
  source('getEffectiveTargetSec','      function setStatus'),
  source('stopAllScheduledAudio','      function schedulePcm16Frame'),
  source('schedulePcm16Frame','      // Clock Sync'),
  source('handleClockPong','      // WebSocket Lifecycle'),
].join('\n');
const create=new Function('state','performance','updateFormatMetric','DRIFT_HIGH_WATER_SEC','DRIFT_HARD_RESET_SEC','MIN_TARGET_BUFFER_SEC',code+'\nreturn {schedulePcm16Frame,handleClockPong,stopAllScheduledAudio}');
function run({ratio,buffer,seed,asymmetric=false}) {
  const epoch=1700000000000;
  const duration=30*60*1000;
  let now=0, emit=0, maxSources=0, maxDelay=0, played=0;
  const errors=[], pending=new Set();
  let s=seed;
  function rand(){s=(Math.imul(s,1664525)+1013904223)>>>0;return s/4294967296}
  const ctx={
    state:'running',
    get currentTime(){return now*ratio/1000},
    resume(){this.state='running';return Promise.resolve()},
    createBuffer(channels,count,rate){const arr=new Float32Array(count);return{duration:count/rate,getChannelData:()=>arr}},
    createBufferSource(){const o={connect(){},disconnect(){},stop(){pending.delete(o)},start(time){o.end=time+o.buffer.duration;pending.add(o);played++;const delay=time*1000/ratio-emit;maxDelay=Math.max(maxDelay,delay);errors.push(delay-buffer)}};return o}
  };
  const state={joined:true,audioCtx:ctx,gainNode:{},streamSampleRate:8000,streamChannels:1,framesReceived:0,droppedFrames:0,lastSeq:null,underruns:0,targetBufferMs:buffer,lipSyncOffsetMs:0,clockOffsetMs:null,nextPlayTime:0,emaSkewSec:0,bestRttMs:Infinity,bestRttAtMs:0,rttMs:null,activeSources:new Set()};
  const f=create(state,{now:()=>now},()=>{},0.12,0.60,0.015);
  function advance(t){now=t;for(const x of pending){if(x.end<=ctx.currentTime){pending.delete(x);x.onended?.()}}}
  let latest=-1;
  const events=[];
  function path(t){return asymmetric?[3,80]:t<600000?[3,3]:t<1200000?[18,32]:[5,10]}
  for(let t=0;t<duration;t+=10){
    const [,down]=path(t);
    const stall=t>0 && t%60000<10 ? t+350 : 0;
    latest=Math.max(latest+0.025,t+down+rand()*8,stall);
    events.push({at:latest,type:'audio',emit:t,seq:1+t/10});
  }
  for(let t=0;t<duration;t+=1500){const[up,down]=path(t);const a=up+rand()*3,b=down+rand()*4;events.push({at:t+a+b,type:'pong',sent:t,host:t+a})}
  events.sort((a,b)=>a.at-b.at);
  // One 10ms 8KHz mono chunk: identical scheduler timing with lower CPU in virtual test.
  const audio=new DataView(new ArrayBuffer(18+80*2));audio.setUint8(0,1);audio.setUint32(13,8000,true);audio.setUint8(17,1);
  const ping=new DataView(new ArrayBuffer(17));ping.setUint8(0,3);
  for(const e of events){
    advance(e.at);
    if(e.type==='audio'){
      emit=e.emit;audio.setUint32(1,e.seq,true);audio.setBigUint64(5,BigInt(epoch+emit),true);
      f.schedulePcm16Frame(audio,audio.byteLength);maxSources=Math.max(maxSources,state.activeSources.size);
    }else{
      ping.setBigUint64(1,BigInt(Math.round(e.sent)),true);ping.setBigUint64(9,BigInt(Math.round(epoch+e.host)),true);f.handleClockPong(ping,ping.byteLength)
    }
  }
  // Extreme future timestamp must not queue anything.
  const before=played;
  audio.setUint32(1,state.lastSeq+1,true);audio.setBigUint64(5,BigInt(epoch+duration+3600000),true);f.schedulePcm16Frame(audio,audio.byteLength);
  assert.equal(played,before);
  const abs=errors.map(Math.abs).sort((a,b)=>a-b), p95=abs[Math.floor(abs.length*0.95)], late=errors.slice(-500).reduce((a,b)=>a+b,0)/500;
  return {buffer,ratio,frames:state.framesReceived,played,drops:state.droppedFrames,underruns:state.underruns,p95TimingErrorMs:p95,lateMeanErrorMs:late,maxSources,maxDelayMs:maxDelay};
}
for(const cfg of [{ratio:1.0005,buffer:60,seed:3},{ratio:0.9995,buffer:180,seed:19}]){
  const m=run(cfg);console.log(JSON.stringify(m)); assert(m.played/m.frames>0.95);assert(m.p95TimingErrorMs<50);assert(Math.abs(m.lateMeanErrorMs)<40);assert(m.maxSources<128);assert(m.maxDelayMs<750);
}
console.log('30-minute actual scheduler deterministic virtual-time gates passed (not hardware latency)');

// Observational confidence limit: a midpoint RTT estimate cannot distinguish
// upstream from downstream latency. No physical output delay is modeled.
const asymmetric=run({ratio:1,buffer:180,seed:3,asymmetric:true});
console.log('Asymmetric path (3ms up, 80ms down), timing estimate only:',JSON.stringify(asymmetric));
assert(asymmetric.played/asymmetric.frames>0.95);
assert(asymmetric.maxSources<128 && asymmetric.maxDelayMs<750);
