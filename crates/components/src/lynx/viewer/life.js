"use strict"

function behavior(bytes){
 const player=new WebAssembly.Instance(new WebAssembly.Module(bytes)).exports
 const names=k=>{
  const a=[]
  for(let i=0;;i++){
   let name=""
   for(let j=0;;j++){
    const v=player.name(k,i,j)
    if(!v)break
    name+=String.fromCharCode(v)
   }
   if(!name)return a
   a.push(name)
  }
 }
 const modes=names(0),postures=names(1),commands=names(2),motions=names(3)
 player.init(crypto.getRandomValues(new Uint32Array(1))[0]||1)
 const get=k=>+player.setting(k).toFixed(3)
 const initial=new Float32Array(player.memory.buffer,player.input(),8)
 const arrangement=Array.from({length:4},(_,i)=>[initial[2*i],initial[2*i+1]])
 const colors=arrangement.map((_,i)=>[0,1,2].map(c=>player.color(i,c)))
 const defaults={objects:arrangement.slice(0,get(12)),mode:modes[get(0)],pose:postures[get(1)],hold_seconds:[get(2),get(3)],glance_seconds:[get(4),get(5)],weights:[get(6),get(7),get(8)],radius:get(9),paw:!!get(10),mind:!!get(11)}
 let rules=defaults
 function configure(update){
  const r={...rules,...update}
  if(r.objects.length>4||r.objects.some(p=>p.length!==2||!p.every(Number.isFinite)))return false
  new Float32Array(player.memory.buffer,player.input(),8).set(r.objects.flat())
  if(r.weights.some(x=>!Number.isInteger(x)||x<0||x>100))return false
  if(!player.config(modes.indexOf(r.mode),postures.indexOf(r.pose),...r.hold_seconds,...r.glance_seconds,...r.weights,r.radius,+r.paw,+r.mind,r.objects.length))return false
  rules=r
  return true
 }
 function act(action,x=NaN,y=NaN,index=-1){
  if(rules.mode==="static"&&postures.includes(action))return configure({pose:action})
  return player.command(commands.indexOf(action),x,y,index)
 }
 function sample(dt=0){
  const p=player.advance(dt)
  const [frame,blendFrame,blend,x,y,heading,gaze,blink,active,count,lift,wide,show,m,queued,contact,...points]=new Float32Array(player.memory.buffer,p,24)
  const objects=Array.from({length:count},(_,i)=>({x:points[2*i],y:points[2*i+1],color:colors[i],lift:i===active?lift:0}))
  return {frame,blendFrame,blend,x,y,heading,gaze,blink,active,objects,wide,show,motion:motions[m],queued:commands[queued],contact:commands[contact],delay:player.delay(),decision:player.decision(),radius:rules.mode==="home"?rules.radius:0}
 }
 return {arrangement,colors,actor:unpackFacets(player,names(4)),defaults,get rules(){return rules},sample,act,configure,modes,postures}
}

const lifestyles={
 home:["Home range","Stay near the starting point. Most decisions keep the lynx in place, sometimes in a different pose."],
 roam:["Free roam","Explore without a home boundary. Long rests and occasional play continue."],
 quiet:["Quiet","Stay in place, alternating between sitting and lying down. No walking or playing."],
 static:["Static pose","Choose one fixed posture. Animation stays off."],
 directed:["Directed","Wait for your next command. On the desktop a Geist can control a lynx in this mode."]
}
const cues={
 look_left:"Look left",look_right:"Look right",look_ahead:"Face ahead",
 swat:"Swat",jump:"Jump",reach:"Reach up",push:"Paw push",pull:"Paw pull",mind_push:"Mind push",mind_pull:"Mind pull"
}
const labels={standing:"Standing",sitting:"Sitting",lying:"Resting",lying_down:"Lying down",getting_up:"Getting up",sitting_down:"Sitting down",standing_up:"Standing up",walking:"Walking",reaching:"Reaching",swatting:"Swatting",jumping:"Jumping",moving_object:"Moving an object"}
let sleepTimer=0,lastLife=0,mapScale=1,mapOrigin=[0,0]
function lifeClock(){
 if(!playing||!state.life||document.hidden||mode!=="model")return 0
 const now=performance.now()
 const elapsed=lastLife?Math.max(0,(now-lastLife)*.001)*rate:0
 lastLife=now
 return elapsed
}
function clearClock(){
 clearTimeout(sleepTimer)
 sleepTimer=0;lastLife=0
}
function settleLife(dt){
 const scene=life.sample(dt)
 state.life=scene
 state.frame=scene.frame
 state.clip="idle"
 const action=cues[scene.contact]||labels[scene.motion]||"Sequence"
 const queued=scene.queued&&(cues[scene.queued]||scene.queued.replaceAll("_"," "))
 const wait=Math.ceil(scene.decision)
 const time=wait>=60?Math.floor(wait/60)+"m "+String(wait%60).padStart(2,"0")+"s":wait+"s"
 const detail=life.rules.mode==="static"?"Fixed pose":!playing?"Paused":queued?"Then "+queued.toLowerCase():wait>0?"Next decision in "+time:life.rules.mode==="directed"&&scene.delay<0?"Waiting for a cue":""
 if(el("now").textContent!==action)el("now").textContent=action
 if(el("due").textContent!==detail)el("due").textContent=detail
 for(const node of $all("[data-cue]")){
  const chosen=({standing:"stand",sitting:"sit",lying:"lie",walking:"walk"})[scene.motion]===node.dataset.cue
  if(node.getAttribute("aria-pressed")!==String(chosen))pressed(node,chosen)
 }
 if(!el("territory").hidden)paintMap(scene)
}
function liveControls(){
 if(!state.life||silverTimeline||mode!=="model"){
  delete document.body.dataset.life
  showMap(false)
  habits(false)
  return
 }
 const key=life.rules.mode
 document.body.dataset.life=key
 el("motion").value="life-"+key
 const options=Object.entries(cues).filter(([name])=>{
  if(name.startsWith("look_"))return true
  if(key==="quiet")return false
  if(name.startsWith("mind_"))return life.rules.mind&&life.rules.objects.length
  if(name==="push"||name==="pull")return life.rules.paw&&life.rules.objects.length
  return true
 })
 const items=[["","Actions"]]
 for(const [id,title] of options){
  if(id.endsWith("push")||id.endsWith("pull")){
   if(life.rules.objects.length>1){
    for(const [i] of life.rules.objects.entries())items.push([id+"."+i,title+" · "+["Amber","Jade","Iris","Rose"][i]])
    continue
   }
  }
  items.push([id,title])
 }
 pick("cue",items)
 if(key==="quiet"||key==="static")showMap(false)
}
function leaveLife(){
 clearClock()
 state.life=null
 liveControls()
}
function startLife(kind,autoplay=true,pose=null){
 stop()
 orbit(false)
 state.lens=null
 resetFit()
 const fixed=pose||({lying:"lie",sitting:"sit"})[state.life?.motion]||"stand"
 const start=kind==="quiet"?"sit":kind==="static"||kind==="directed"?fixed:"stand"
 life.configure({mode:kind,pose:pose||start})
 settleLife(0)
 liveControls()
 if(autoplay&&kind!=="static"&&draw)play()
 else redraw()
}
function commandLife(action,x,y,index){
 if(!state.life)return
 life.sample(lifeClock())
 if(!life.act(action,x,y,index)){
  el("due").textContent="Choose a reachable point while settled"
  return
 }
 clearClock()
 settleLife(0)
 if(!playing&&life.rules.mode!=="static")play()
 else redraw()
}
function scheduleLife(){
 clearTimeout(sleepTimer)
 if(!playing||!state.life||state.life.delay<0||turning||document.hidden)return
 const wait=state.life.decision>0?Math.min(1,state.life.delay):state.life.delay
 if(wait>0)sleepTimer=setTimeout(()=>{if(!loop)loop=requestAnimationFrame(tick)},Math.ceil(1000*wait/rate))
}
function rulesForm(r){
 const [a,b]=r.hold_seconds,[lo,hi]=r.glance_seconds,[stay,walk,toy]=r.weights
 for(const [id,value] of Object.entries({minHold:a,maxHold:b,minLook:lo,maxLook:hi,stayWeight:stay,walkWeight:walk,toyWeight:toy,radius:r.radius}))el(id).value=value
 el("objects").value=r.objects.length
 el("paw").checked=r.paw
 el("mind").checked=r.mind
 el("behaviorHelp").textContent=lifestyles[r.mode][1]
 el("homeInput").hidden=r.mode!=="home"
 el("timing").hidden=r.mode==="directed"
 el("odds").hidden=r.mode==="directed"||r.mode==="quiet"
 el("methods").hidden=r.mode==="quiet"
 el("ruleError").textContent=""
}
function habits(open){
 if(open){
  settings(false)
  showMap(false)
  rulesForm(life.rules)
 }
 el("habitat").hidden=!open
 el("habits").setAttribute("aria-expanded",String(open))
}
function showMap(on){
 el("territory").hidden=!on
 pressed(el("mapToggle"),on)
 if(on){
  habits(false);settings(false)
  paintMap(state.life)
 }
}
function paintMap(s){
 const ctx=el("map").getContext("2d")
 ctx.clearRect(0,0,360,360)
 const d=Math.hypot(s.x,s.y)
 mapOrigin=s.radius?[0,0]:[s.x,s.y]
 mapScale=150/(s.radius?Math.max(s.radius,d):5)
 const project=(x,y)=>[180+(x-mapOrigin[0])*mapScale,180+(y-mapOrigin[1])*mapScale]
 function dot(x,y,r,color){
  ctx.fillStyle=color
  ctx.beginPath();ctx.arc(...project(x,y),r,0,2*Math.PI);ctx.fill()
 }
 for(let i=-6;i<=6;i++)for(let j=-6;j<=6;j++)dot(Math.round(mapOrigin[0])+i,Math.round(mapOrigin[1])+j,2.2,"#8b9e9b")
 if(s.radius){
  ctx.beginPath();ctx.arc(...project(0,0),mapScale*s.radius,0,Math.PI*2)
  ctx.strokeStyle="#527873";ctx.lineWidth=2;ctx.stroke()
 }
 dot(0,0,7,"#93a9aa")
 if(s.show)for(const o of s.objects)dot(o.x,o.y,11,"rgb("+o.color.join(",")+")")
 ctx.save()
 ctx.translate(...project(s.x,s.y));ctx.rotate(s.heading)
 ctx.fillStyle="#184b46"
 ctx.beginPath();ctx.moveTo(0,-20);ctx.lineTo(14,13);ctx.lineTo(0,8);ctx.lineTo(-14,13);ctx.closePath();ctx.fill()
 ctx.restore()
 el("coordinates").textContent=s.motion==="walking"?s.x.toFixed(1)+", "+s.y.toFixed(1)+" m":"Click to walk"
}
function setupLife(){
 const switcher=el("motion")
 const group=document.createElement("optgroup")
 group.label="Animation study"
 group.append(...Array.from(switcher.children))
 const states=document.createElement("optgroup")
 states.label="Behavior"
 for(const [key,[name]] of Object.entries(lifestyles))states.append(new Option(name,"life-"+key))
 states.id="modes"
 switcher.append(states,group)
 switcher.onchange=()=>{
  const key=switcher.value
  if(key.startsWith("life-"))startLife(key.slice(5))
  else changeAction(key)
 }
 for(const b of $all("[data-cue]"))b.onclick=()=>commandLife(b.dataset.cue)
 el("cue").onchange=e=>{
  const [action,index]=e.target.value.split(".")
  if(action)commandLife(action,undefined,undefined,index===undefined?-1:+index)
  e.target.value=""
 }
 click("mapToggle",()=>showMap(el("territory").hidden))
 el("map").onclick=e=>{
  const rect=e.target.getBoundingClientRect()
  const point=[(e.clientX-rect.left)/rect.width,(e.clientY-rect.top)/rect.height].map((t,i)=>mapOrigin[i]+(360*t-180)/mapScale)
  commandLife("move",...point)
 }
 click("habits",()=>habits(el("habitat").hidden))
 click("closeHabits",()=>habits(false))
 click("defaultRules",()=>rulesForm({...life.defaults,mode:life.rules.mode}))
 el("habitat").onsubmit=e=>{
  e.preventDefault()
  const values=(...ids)=>ids.map(id=>el(id).valueAsNumber)
  const update={objects:life.arrangement.slice(0,+el("objects").value),hold_seconds:values("minHold","maxHold"),glance_seconds:values("minLook","maxLook"),weights:values("stayWeight","walkWeight","toyWeight"),radius:el("radius").valueAsNumber,paw:el("paw").checked,mind:el("mind").checked}
  life.sample(lifeClock())
  if(life.configure(update)){
   clearClock();settleLife(0);liveControls();habits(false);redraw()
  }else el("ruleError").textContent="Check the time ranges and a total of 100%. Wait for any object in motion before replacing it."
 }
 document.addEventListener("pointerdown",e=>{if(!e.target.closest("#habitat,#habits"))habits(false)})
 document.addEventListener("keydown",e=>{if(e.key==="Escape"){habits(false);showMap(false)}})
}
