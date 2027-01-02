async count => {
  const video=document.querySelector("video")
  const ctx=document.createElement("canvas").getContext("2d",{willReadFrequently:true})
  const updates=[], phases=[], display=[], intervals=[], rt=[], predicted=[]
  const stats=async()=>{
    const values=await window.measured.getStats()
    return [...values.values()].find(s=>s.type==="inbound-rtp"&&s.kind==="video")
  }
  const sample=()=>{
    ctx.drawImage(video,0,48,192,1,0,0,192,1)
    const p=ctx.getImageData(0,0,192,1).data
    let press=0
    for(let i=0;i<8;i++) if (p[(72+i*16)*4+1]>130) press |= 1<<i
    const green=p[1]>180 && p[0]<75
    const red=p[0]>180 && p[1]<75
    return ((press&1) ? green : red) ? press : -1
  }
  video.focus()
  const start=await stats()
  const initial=performance.now()
  let request,last
  if (sample()!==0) throw Error("unexpected initial marker")
  let active=true
  function observe(now,meta){
    const value=sample()
    const ts=performance.now()
    if (last) intervals.push(now-last)
    last=now
    if (meta.processingDuration!=null) phases.push(meta.processingDuration*1000)
    if (meta.receiveTime!=null) display.push(ts-meta.receiveTime)
    if (request && value===((rt.length+1)&255)){
      rt.push(ts-request)
      predicted.push(meta.expectedDisplayTime-request)
      request=null
    }
    updates.push(ts)
    if(active) video.requestVideoFrameCallback(observe)
  }
  video.requestVideoFrameCallback(observe)
  for(let i=0;i<count;i++){
    await new Promise(resolve=>setTimeout(resolve,55+(i*31)%71))
    if(window.interruptLink && i===Math.floor(count/2)) await window.interruptLink()
    request=performance.now()
    for(const type of ["keydown","keyup"]){
      video.dispatchEvent(new KeyboardEvent(type,{key:"x",code:"KeyX",bubbles:true,cancelable:true}))
    }
    while(request){
      if(performance.now()-request>3000) throw Error("remote did not acknowledge input")
      await new Promise(resolve=>setTimeout(resolve,2))
    }
  }
  active=false
  const elapsed=(performance.now()-initial)/1000
  const end=await stats()
  const delta=k=>end[k]-start[k]
  const perFrame=k=>1000*delta(k)/delta("framesDecoded")
  return {
    route:document.querySelector("#route").textContent.split("，")[0],
    width:end.frameWidth,height:end.frameHeight,decoder:end.decoderImplementation,elapsed,
    mbps:8*delta("bytesReceived")/elapsed/1e6,
    decodeFps:delta("framesDecoded")/elapsed,
    keyframes:delta("keyFramesDecoded"),
    pli:delta("pliCount"),
    nack:delta("nackCount"),
    callbacksPerSec:updates.length/elapsed,
    drop:delta("framesDropped"),lost:delta("packetsLost"),
    decodeAvg:perFrame("totalDecodeTime"),jitterAvg:1000*delta("jitterBufferDelay")/delta("jitterBufferEmittedCount"),
    rt,predicted,intervals,phases,display
  }
}
