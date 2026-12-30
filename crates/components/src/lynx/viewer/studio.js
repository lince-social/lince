"use strict"
const el=id=>document.getElementById(id)
const $all=query=>Array.from(document.querySelectorAll(query))
const use=(id,icon)=>el(id).querySelector("use").setAttribute("href","#i-"+icon)
const click=(id,fn)=>el(id).addEventListener("click",fn)
const pressed=(node,value)=>node.setAttribute("aria-pressed",String(value))
const pick=(id,values)=>el(id).replaceChildren(...values.map(([value,name])=>new Option(name,value)))
const life=behavior(decodeBase64(library.player))
delete library.player
const actor=life.actor
let silverTimeline=false
const compact=!library.geometry
document.body.toggleAttribute("data-compact",compact)
const hasWalk=compact||library.frames>=595
const actions={
 stride:["Snow walk",1+actor.begin,actor.end,-72,5],
 snow:["Start & stop",451,actor.frames,-63,5],
 idle:["Standing",1,72,-42,6],
 approach:["Approach",73,144,-22,5],
 lie:["Lie down",201,236,62,6],
 rest:["Resting",237,308,41,7],
 rise:["Get up",309,344,67,7],
 sit:["Sit & rise",345,406,-46,3],
 leap:["Leap",169,200,-86,3],
 swat:["Low swat",145,168,68,4],
 reach:["High swat",407,450,42,11],
 all:["All actions",1,actor.frames,-54,5]
}
if(!hasWalk){delete actions.stride;delete actions.snow}
const shots=library.photos
const segments=[
 ["Approach",1.871,3.053,-43,12],
 ["Profile",3.049,4.206,-69,7],
 ["Broadside",4.206,5.414,-83,7],
 ["Passing",7.933,9.127,-106,6],
 ["Moving away",9.127,10.337,-122,8]
]
const still={clip:hasWalk?"stride":"approach",frame:hasWalk?524:109,light:-47,sheen:1,quality:"auto",coat:"silver",focus:"body",yaw:-55,pitch:6,zoom:1,dx:0,dy:0}
let state={...still},mode="model",model=null,draw=null,playing=false,turning=false,shot=0,layout="wipe",version="snow",imageZoom=1,panX=0,panY=0,split=50,segment=1
let last=0,position=0,rate=1,loop=0,dirty=false,cooling=0,graphic=null,beforeStudy=null,gaitClock=NaN
const video=el("clip")
const photo=()=>shots[shot]
const isLive=()=>mode==="model"||mode==="gait"
function setMode(m){
 if(compact)return
 if(!["gait","model","renders","compare"].includes(m))return
 if(mode===m&&m!=="model")return
 stop()
 orbit(false)
 settings(false)
 if(mode==="gait"&&beforeStudy)state=beforeStudy
 mode=m
 document.body.dataset.mode=m
 liveControls()
 for(const item of $all("[data-tab]"))pressed(item,item.dataset.tab===m)
 if(m==="gait"){
  beforeStudy={...state}
  leaveLife()
  if(!video.getAttribute("src"))video.src=library.movie
  video.muted=true
  selectSegment(segment)
 }else if(isLive()){
  updateInputs()
  redraw()
 }else updateImage()
}
function resetFit(){
 state.zoom=1;state.dx=0;state.dy=0;state.focus="body";state.lens=null
 pressed(el("focus"),false)
}
function aim(yaw,pitch){
 state.yaw=yaw+(state.life?.heading||0)/rad;state.pitch=pitch
 state.lens=null
 redraw()
}
function changeAction(key,autoplay=true){
 if(!Object.hasOwn(actions,key))return
 stop();orbit(false);leaveLife()
 state.clip=key
 const [name,start,end,yaw,pitch]=actions[key]
 state.frame=start
 resetFit();aim(yaw,pitch)
 const n=shots.findIndex(x=>x.clip===key)
 if(n!==-1)shot=n
 highlight()
 updateInputs()
 if(autoplay)play()
}
function highlight(){
 $all(".shot").forEach((button,k)=>pressed(button,k===shot))
}
function showShot(k,open=false){
 if(compact)return
 shot=(k+shots.length)%shots.length
 highlight()
 const button=el("film").children[shot]
 if(el("film").scrollWidth>el("film").clientWidth)button.scrollIntoView({block:"nearest",inline:"nearest",behavior:"smooth"})
 if(!open&&!isLive()){updateImage();return}
 const view=photo()
 if(mode!=="model")setMode("model")
 stop();orbit(false);resetFit();leaveLife()
 state.clip=view.clip
 state.frame=view.frame
 state.vertical=view.tall
 aim(view.camera[1],view.camera[2])
 state.lens=view.camera
 updateInputs()
}
function resetView(){
 orbit(false)
 resetFit()
 const a=mode==="gait"?segments[segment]:actions[state.clip]
 aim(a[3],a[4])
}
function settings(open){
 if(open){habits(false);showMap(false)}
 el("studioSettings").hidden=!open
 el("light").setAttribute("aria-expanded",String(open))
}
function setRate(){
 if(state.life){settleLife(lifeClock());clearClock();redraw()}
 rate=+el("rate").value
 video.playbackRate=rate
 last=0
}
function timeline(){
 if(mode==="gait"){
  if(silverTimeline)return hasWalk?[507,535]:[97,120]
  const i=[1,2,3,6,7][segment]
  return [1+actor.begin+Math.round(actor.contacts[i]),actor.begin+Math.round(actor.contacts[i+1])]
 }
 return actions[state.clip].slice(1,3)
}
function setTimeline(silver){
 if(silver===silverTimeline)return
 const [from,to]=timeline(),fraction=position/(to-from+1)
 const stride=actions.stride,travel=actions.snow
 const remap=view=>{
  if(!view||view.frame<451)return
  const f=view.frame
  if(f>=stride[1]&&f<stride[2]+1){
   const t=f-stride[1],contacts=actor.contacts
   if(silver){
    const i=contacts.findIndex(q=>q>t)-1
    view.frame=507+29*((i%2)+(t-contacts[i])/(contacts[i+1]-contacts[i]))
   }else{
    const i=Math.floor(t/29)
    view.frame=1+actor.begin+contacts[i]+((t%29)/29)*(contacts[i+1]-contacts[i])
   }
  }else if(f>stride[2]){
   const t=(f-stride[2]-1)/(travel[2]-stride[2])
   view.frame=silver?565+31*t:actor.end+1+(actor.frames-actor.end)*t
  }
 }
 remap(state)
 if(mode==="gait")remap(beforeStudy)
 silverTimeline=silver
 if(hasWalk){
  stride[1]=silver?507:1+actor.begin
  stride[2]=silver?564:actor.end
  travel[2]=silver?595:actor.frames
 }
 actions.all[2]=silver?library.frames:actor.frames
 const [a,b]=timeline()
 if(mode==="gait")state.frame=a+fraction*(b-a+1)
 if(silver)state.frame=Math.floor(state.frame)
 updateInputs()
}
function updateInputs(){
 if(state.life){liveControls();return}
 el("motion").value=state.clip
 el("segment").value=segment
 const [a,b]=timeline()
 el("time").max=b-a
 position=between(state.frame-a,0,b-a+.999999)
 updateTime()
}
function updateTime(){
 const [a,b]=timeline()
 const value=Math.floor(state.frame)-a
 el("time").value=value
 el("track").style.setProperty("--progress",(100*value/Math.max(1,b-a))+"%")
 el("counter").textContent=String(value+1).padStart(2,"0")+" / "+(b-a+1)
 if(mode==="gait"){
  const p=position/(b-a+1)
  const t=segments[segment]
  el("stamp").textContent=(t[1]+p*(t[2]-t[1])).toFixed(2)+" s"
  el("phase").textContent=Math.round(p*100)+"%"
  const choices=$all("[data-at]")
  const index=choices.reduce((j,x,k)=>Math.abs(+x.dataset.at-p)<Math.abs(+choices[j].dataset.at-p)?k:j,0)
  choices.forEach((x,k)=>pressed(x,k===index))
 }
}
function scrub(value){
 if(state.life)return
 const [a,b]=timeline()
 stop()
 position=Number.isFinite(value)?((value%(b-a+1))+(b-a+1))%(b-a+1):0
 state.frame=a+Math.floor(position)
 if(mode==="gait")syncVideo()
 updateTime();redraw()
}
function syncVideo(){
 const [a,b]=timeline(),q=segments[segment]
 const target=q[1]+position/(b-a+1)*(q[2]-q[1])
 gaitClock=target
 if(video.readyState>=1&&Math.abs(video.currentTime-target)>.008)video.currentTime=target
}
function selectSegment(i){
 stop()
 const q=segments[i]
 state.clip=hasWalk?"stride":"approach"
 segment=i
 state.frame=timeline()[0]
 resetFit();aim(q[3],q[4])
 updateInputs();scrub(0)
}
function play(){
 if(!isLive()||!draw||state.life&&life.rules.mode==="static")return
 if(playing){stop();return}
 if(!state.life&&mode==="model"&&position>=timeline()[1]-timeline()[0]&&state.clip!=="stride")position=0
 playing=true;last=0
 if(state.life){clearClock();settleLife(0)}
 use("play","pause")
 el("play").dataset.playing="true"
 el("play").setAttribute("aria-label","Pause")
 if(mode==="gait"){
  syncVideo();setRate()
  video.play().catch(e=>{if(playing&&e.name!=="AbortError"){stop();el("stamp").textContent="Video playback unavailable"}})
 }
 redraw()
}
function stop(){
 const since=state.life?lifeClock():0
 clearClock()
 playing=false
 if(state.life)settleLife(since)
 use("play","play")
 el("play").setAttribute("aria-label","Play")
 el("play").dataset.playing="false"
 video.pause()
 redraw()
}
function orbit(value){
 turning=value
 last=0
 pressed(el("turn"),value)
 if(value)state.lens=null
 redraw()
}
function redraw(interacting=false){
 dirty=true
 if(interacting)cooling=performance.now()+153
 if(!loop&&isLive()&&draw)loop=requestAnimationFrame(tick)
}
function tick(ms){
 loop=0
 if(!isLive()||!draw)return
 const dt=last?Math.min((ms-last)*.001,.12):0
 last=ms
 if(playing&&state.life){
  const prior=state.life
  settleLife(lifeClock())
  if(prior.delay===0||state.life.delay===0||prior.frame!==state.frame||prior.gaze!==state.life.gaze||prior.blink!==state.life.blink)dirty=true
 }else if(playing){
  const [a,b]=timeline(),n=b-a+1
  if(mode==="gait"){
   const [,begin,end]=segments[segment]
   if(video.currentTime>=end-.002){
    video.currentTime=begin+((video.currentTime-end)%(end-begin))
   }
   position=between((video.currentTime-begin)/(end-begin),0,.999999)*n
  }else {
   position+=dt*rate*(silverTimeline?library.fps:actor.fps)
   if(state.clip==="stride")position%=n
   else if(position>=n-1){position=n-1;stop()}
  }
  const frame=a+(silverTimeline?Math.floor(position):position)
  if(frame!==state.frame){
   const changed=Math.floor(frame)!==Math.floor(state.frame)
   state.frame=frame
   if(changed)updateTime()
   dirty=true
  }
 }
 if(turning){state.yaw+=dt*23;dirty=true}
 const dynamic=turning||(playing&&(!state.life||state.life.delay===0))||ms<cooling
 if(!dynamic&&cooling){cooling=0;dirty=true}
 if(dirty){
  dirty=false
  const previous=graphic
  graphic=draw(state,dynamic)
  if(!silverTimeline&&graphic!==previous)el("faces").textContent=graphic.toLocaleString("en")+" triangles"
  const v=(((state.yaw-(state.life?.heading||0)/rad)%360)+360)%360
  el("dial").querySelector("i").style.transform="rotate("+(-v)+"deg)"
  el("azimuth").textContent=Math.round(v>=180?v-360:v)+"°"
  for(const b of $all("[data-view]")){
   const y=angles[b.dataset.view]
   pressed(b,Math.abs(Math.sin(.5*rad*(v-y[0])))<.009&&Math.abs(state.pitch-y[1])<1)
  }
 }
 if(dynamic&&!loop)loop=requestAnimationFrame(tick)
 else if(!loop&&state.life)scheduleLife()
}
function displayColor(){
 el("sunValue").textContent=el("sun").value+"°"
 el("tintValue").textContent=el("tint").value+"%"
 state.light=Number(el("sun").value)
 state.sheen=el("shimmer").checked?+el("tint").value/100:0
 state.coat=el("coat").checked?"silver":"clay"
 state.quality=el("quality").value
 state.detail=el("detail").value
 el("tint").disabled=!el("shimmer").checked||!el("coat").checked
 el("shimmer").disabled=!el("coat").checked
 redraw(true)
}
function focus(){
 state.focus=state.focus==="body"?"head":state.focus==="head"?"shoulder":"body"
 state.lens=null
 state.zoom=1;state.dx=0;state.dy=0
 pressed(el("focus"),state.focus!=="body")
 redraw()
}
function zoom(k){
 state.zoom=between(state.zoom*k,.5,5.5)
 redraw(true)
}
function setupFilm(){
 shots.forEach((s,i)=>{
  const button=document.createElement("button")
  button.className="shot"
  button.title=s.title
  const img=new Image()
  img.src=s.thumb||s.snow
  img.alt=""
  const ix=document.createElement("small")
  ix.textContent=String(i+1).padStart(2,"0")
  button.append(img,ix,s.title)
  button.addEventListener("click",()=>showShot(i))
  el("film").append(button)
 })
 highlight()
}
function imageReset(){
 imageZoom=1;panX=0;panY=0
 syncImage()
}
function syncImage(){
 const box=el("pictures")
 const same=el("first").getBoundingClientRect()
 const hold=el("second").getBoundingClientRect()
 const x=Math.max(0,hold.width*(imageZoom-1)*.5)
 const y=Math.max(0,hold.height*(imageZoom-1)*.5)
 panX=between(panX,-x,x);panY=between(panY,-y,y)
 box.style.setProperty("--z",imageZoom)
 box.style.setProperty("--x",panX+"px")
 box.style.setProperty("--y",panY+"px")
 box.style.setProperty("--split",split+"%")
 el("divider").setAttribute("aria-valuenow",Math.round(split))
 pressed(el("fit"),imageZoom>1)
}
function zoomPhoto(k,x=0,y=0){
 const z=imageZoom
 imageZoom=between(z*k,1,6)
 panX=x-(x-panX)*imageZoom/z
 panY=y-(y-panY)*imageZoom/z
 syncImage()
}
function updateImage(){
 const s=photo()
 el("name").textContent=s.title
 el("number").textContent=String(shot+1).padStart(2,"0")+" / "+String(shots.length).padStart(2,"0")
 el("pictures").dataset.layout=mode==="compare"?layout:"full"
 el("ref").src=s.source;el("ref").alt=s.title+" reference"
 let options=[["snow","Daylight"],["head","Face"],["opposite","Reverse"],["silver","Studio"],["clay","Clay"]].filter(([key])=>s[key])
 if(!s[version])version="snow"
 const chosen=mode==="compare"?"snow":version
 el("shot").src=s[chosen];el("shot").alt=s.title+" Blender render"
 el("renderLabel").textContent=mode==="compare"?"Blender":"Cycles · "+options.find(([key])=>key===chosen)[1]
 el("renderType").replaceChildren(...options.map(([key,title])=>{
  const button=document.createElement("button")
  button.textContent=title;pressed(button,chosen===key)
  button.addEventListener("click",()=>{version=key;updateImage()})
  return button
 }))
 $all("[data-layout]").filter(node=>node.tagName==="BUTTON").forEach(b=>pressed(b,b.dataset.layout===layout))
 split=50
 imageReset()
}
const angles={front:[0,4],left:[90,4],right:[-90,4],back:[180,4],above:[-90,72]}
function gestures(node){
 const fingers=new Map()
 let mode,spread
 const live=node.id==="animal"||node.id==="facets"
 node.oncontextmenu=e=>e.preventDefault()
 const coords=()=>{
  const f=[...fingers.values()]
  if(f.length===1)return [...f[0],0]
  const [a,b]=f
  return [(a[0]+b[0])*.5,(a[1]+b[1])*.5,Math.hypot(a[0]-b[0],a[1]-b[1])]
 }
 function divide(x){
  const rect=node.getBoundingClientRect()
  split=between((x-rect.left)*100/rect.width,0,100)
  syncImage()
 }
 node.addEventListener("pointerdown",e=>{
  if(live)orbit(false)
  node.setPointerCapture(e.pointerId)
  fingers.set(e.pointerId,[e.clientX,e.clientY])
  spread=coords()
  mode=live?(e.shiftKey||e.button===2?"pan":"orbit"):(e.target.closest("#divider")||(imageZoom===1&&layout==="wipe"&&document.body.dataset.mode==="compare")?"split":"pan")
  if(mode==="split"&&fingers.size===1)divide(e.clientX)
  el("gallery").classList.add("drag")
 })
 node.addEventListener("pointermove",e=>{
  if(!fingers.has(e.pointerId))return
  fingers.set(e.pointerId,[e.clientX,e.clientY])
  const [x,y,r]=coords(),dx=x-spread[0],dy=y-spread[1],box=node.getBoundingClientRect()
  if(fingers.size>1&&spread[2]>0){
   if(live)zoom(r/spread[2]);else zoomPhoto(r/spread[2])
  }
  if(live){
   if(mode==="pan"||fingers.size>1){
    state.dx=between(state.dx+dx/box.width,-1.2,1.2);state.dy=between(state.dy+dy/box.height,-1.2,1.2)
   }else{
    state.lens=null
    state.yaw-=dx*238/Math.max(420,box.width)
    state.pitch=between(state.pitch+dy*141/Math.max(300,box.height),-46,87)
   }
   redraw(true)
  }else if(mode==="split"&&fingers.size===1)divide(x)
  else{panX+=dx;panY+=dy;syncImage()}
  spread=[x,y,r]
 })
 const finish=e=>{
  fingers.delete(e.pointerId)
  if(fingers.size)spread=coords()
  else el("gallery").classList.remove("drag")
 }
 node.addEventListener("lostpointercapture",finish)
 node.addEventListener("pointercancel",finish)
 node.addEventListener("dblclick",()=>{if(live)resetView();else imageReset()})
 node.addEventListener("wheel",e=>{
  e.preventDefault()
  const q=Math.exp(-between(e.deltaY*(e.deltaMode?18:1),-250,250)*.00175)
  if(live)zoom(q)
  else{
   const rect=(e.target.closest(".mount")||el("second")).getBoundingClientRect()
   zoomPhoto(q,e.clientX-rect.x-rect.width*.5,e.clientY-rect.y-rect.height*.5)
  }
 },{passive:false})
}

function setup(){
 pick("motion",Object.entries(actions).map(([id,a])=>[id,a[0]]))
 pick("segment",segments.map((v,i)=>[i,v[0]]))
 el("play").disabled=true
 setupLife()
 el("segment").onchange=()=>selectSegment(+el("segment").value)
 el("rate").onchange=setRate
 el("time").oninput=()=>scrub(+el("time").value)
 for(const id of ["sun","tint","quality","detail","shimmer","coat"])el(id).oninput=displayColor
 for(const item of $all("[data-tab]"))item.onclick=()=>setMode(item.dataset.tab)
 for(const item of $all("button[data-layout]"))item.onclick=()=>{layout=item.dataset.layout;updateImage()}
 for(const item of $all("button[data-at]"))item.onclick=()=>{const [a,b]=timeline();scrub(Math.round(+item.dataset.at*(b-a+1)))}
 for(const item of $all("button[data-view]"))item.onclick=()=>{orbit(false);aim(...angles[item.dataset.view])}
 click("fs",()=>{if(document.fullscreenElement)document.exitFullscreen();else document.documentElement.requestFullscreen()})
 document.addEventListener("fullscreenchange",()=>use("fs",document.fullscreenElement?"collapse":"expand"))
 click("help",()=>{stop();orbit(false);el("info").showModal()})
 click("play",play)
 click("prev",()=>scrub(Math.round(position)-1))
 click("next",()=>scrub(Math.round(position)+1))
 click("in",()=>zoom(1.22));click("out",()=>zoom(1/1.22))
 click("focus",focus);click("reset",resetView)
 click("turn",()=>orbit(!turning))
 click("light",()=>settings(el("studioSettings").hidden))
 click("closeSettings",()=>settings(false))
 click("resetSettings",()=>{
  el("sun").value=-47;el("tint").value=100
  el("shimmer").checked=el("coat").checked=true
  el("quality").value=el("detail").value="auto"
  displayColor()
 })
 click("pose",()=>showShot(shot,true))
 click("fit",()=>{if(imageZoom>1)imageReset();else zoomPhoto(2.25)})
 click("save",()=>{
  const a=document.createElement("a")
  a.href=el("shot").src
  a.download="Taiga-"+(shot+1)+"-"+(mode==="compare"?"snow":version)+".png"
  a.click()
 })
 el("save").title="Save full-resolution image"
 el("save").setAttribute("aria-label",el("save").title);use("save","download")
 click("earlier",()=>showShot(shot-1))
 click("later",()=>showShot(shot+1))
 gestures(el("pictures"));gestures(el("animal"));gestures(el("facets"))
 video.addEventListener("loadedmetadata",syncVideo)
 video.addEventListener("error",()=>{el("stamp").textContent="Open in an H.264 browser"})
 document.addEventListener("pointerdown",e=>{
  if(!e.target.closest("#studioSettings,#light"))settings(false)
 })
 document.addEventListener("keydown",e=>{
  if(el("info").open||e.altKey||e.ctrlKey||e.metaKey)return
  if(e.key==="Escape")settings(false)
  if(e.target.matches("select,input,button")&&e.code!=="Space")return
  if(e.target.matches("select,input"))return
  const step=e.key==="ArrowRight"?1:e.key==="ArrowLeft"?-1:0
  if(step){
   e.preventDefault()
   if(e.target===el("divider")){split=between(split+step*2,0,100);syncImage()}
   else if(state.life)aim(state.yaw-state.life.heading/rad+step*10,state.pitch)
   else if(isLive())scrub(Math.round(position)+step)
   else showShot(shot+step)
  }
  if(e.code==="Space"&&isLive()){
   e.preventDefault()
   if(!e.repeat)play()
  }
  if(e.key==="+"||e.key==="="){if(isLive())zoom(1.12);else zoomPhoto(1.12)}
  if(e.key==="-"){if(isLive())zoom(1/1.12);else zoomPhoto(1/1.12)}
  if(e.key==="0"){if(isLive())resetView();else imageReset()}
  if(e.key>="1"&&e.key<="6")showShot(+e.key-1)
 })
 new ResizeObserver(()=>{redraw();syncImage()}).observe(document.querySelector("main"))
 let resume=false
 document.addEventListener("visibilitychange",()=>{
  if(document.hidden){resume=!!state.life&&playing;stop();orbit(false)}
  else if(resume){resume=false;if(!playing&&state.life)play()}
 })
 setupFilm()
 updateInputs()
 displayColor()
 el("credit").textContent="The six snowy concepts and the live Eurasian lynx clip are your references. The clip has no audio in this study. "+library.note
 const options=new URLSearchParams(location.search)
 if(["0","1","2"].includes(options.get("detail"))){
  el("detail").value=options.get("detail")
  displayColor()
 }
 if(options.has("view"))setMode(options.get("view"))
 if(options.has("shot"))showShot(between(Math.floor(Number(options.get("shot"))||1)-1,0,5))
 if(options.has("action"))changeAction(options.get("action"),false)
 if(options.has("frame")&&isLive())scrub(+options.get("frame")-timeline()[0])
 if(options.has("angle"))aim(+options.get("angle"),+options.get("pitch")||4)
 if(options.get("layout")==="pair"){layout="pair";updateImage()}
}
function viewerError(error){
 el("spinner").hidden=true
 el("rendererror").textContent="The interactive view needs WebGL 2. "+(compact?"":"Renders and Compare remain available. ")+error.message
 el("rendererror").hidden=false
 el("play").disabled=true
 draw=null
 stop();orbit(false)
 console.error(error)
}
function decodeBase64(s){
 return Uint8Array.fromBase64?Uint8Array.fromBase64(s):Uint8Array.from(atob(s),c=>c.charCodeAt(0))
}
let original=null,low=null,loading=false
function switchStyle(name){
 if((compact&&name==="silver")||!["black","white","ghost","silver"].includes(name))name="white"
 const silver=name==="silver"
 if(silver&&state.life){stop();leaveLife();state.clip="idle";state.frame=1;position=0}
 el("modes").disabled=silver
 el("modes").hidden=silver
 document.body.dataset.style=name
 for(const item of $all("[data-variant]"))pressed(item,item.dataset.variant===name)
 el("facets").hidden=silver
 el("animal").hidden=!silver
 el("groomControls").hidden=!silver
 el("facetControls").hidden=silver
 setTimeline(silver)
 el("lightTitle").textContent=el("lightHeadline").textContent=silver?"Coat & light":"Light & detail"
 el("rendererror").hidden=true
 try{
  if(!silver){
   if(!low)low=createFacets(el("facets"),el("ground"),actor)
   draw=low
  }else{
   if(!original&&!model&&!window.geometry){
    draw=null
    el("spinner").hidden=false
    el("play").disabled=true
    if(loading)return
    const script=document.createElement("script")
    script.src=library.geometry
    script.onload=()=>{loading=false;if(document.body.dataset.style==="silver")switchStyle("silver")}
    script.onerror=()=>{loading=false;if(document.body.dataset.style==="silver")viewerError(Error("The model file is missing."))}
    loading=true
    document.body.append(script)
    return
   }
   if(!model){
    model=unpack(decodeBase64(window.geometry))
    window.geometry=null
    if(model.frames!==library.frames)throw Error("The animation and gallery are from different revisions.")
   }
   if(!original)original=createStage(el("animal"),el("ground"),model)
   draw=original
  }
  el("spinner").hidden=true
  el("play").disabled=false
  last=0
  redraw()
 }catch(error){viewerError(error)}
}
setup()
for(const item of $all("[data-variant]"))item.onclick=()=>switchStyle(item.dataset.variant)
for(const id of ["animal","facets"]){
 const canvas=el(id)
 canvas.addEventListener("webglcontextlost",e=>{
  e.preventDefault()
  if(id==="animal")original=null
  else low=null
  if(!canvas.hidden)viewerError(Error("The graphics context was lost."))
 })
 canvas.addEventListener("webglcontextrestored",()=>{
  if(!canvas.hidden)switchStyle(document.body.dataset.style)
 })
}
const query=new URLSearchParams(location.search)
switchStyle(query.get("style"))
const automatic=!query.has("play")&&!query.has("frame")&&!matchMedia("(prefers-reduced-motion: reduce)").matches
if(mode==="model"&&!silverTimeline&&!["frame","action","shot"].some(k=>query.has(k))){
 const initial=life.modes.includes(query.get("behavior"))?query.get("behavior"):"home"
 const pose=life.postures.includes(query.get("pose"))?query.get("pose"):null
 startLife(initial,automatic||query.get("play")==="1",pose)
}else if(query.get("play")==="1"||(automatic&&compact))play()
