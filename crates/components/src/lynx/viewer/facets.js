"use strict"
function unpackFacets(player,names){
 const bytes=new Uint8Array(player.memory.buffer,player.data(),player.size())
 const data=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength)
 let offset=0
 const take=count=>{
  const result=bytes.subarray(offset,offset+count)
  offset+=count
  if(result.length!==count)throw Error("Incomplete lynx data")
  return result
 }
 const word=()=>{offset+=2;return data.getUint16(offset-2,true)}
 const float=()=>{offset+=4;return data.getFloat32(offset-4,true)}
 const decoder=new TextDecoder()
 if(decoder.decode(take(4))!=="LXF1")throw Error("Unknown lynx format")
 const fps=word(),count=word(),lods=word(),marks=word(),begin=word(),end=word(),steps=word()
 const starts=Array.from({length:marks},word),frames=starts.at(-1)
 const contacts=Array.from({length:steps},float)
 offset=player.geometry()
 if(count!==names.length)throw Error("Unexpected joint count")
 const meshes=[]
 for(let i=0;i<lods;i++){
  const count=word(),faces=word(),body=word()
  meshes.push({count,faces,body,vertices:take(count*16).slice(),indices:take(faces*6).slice()})
 }
 if(offset!==bytes.length||lods!==3||marks!==11||end-begin!==Math.round(contacts.at(-1)))throw Error("Unexpected animation layout")
 function pose(frame,bones){
  const p=player.pose(frame)
  bones.set(new Float32Array(player.memory.buffer,p,bones.length))
  return player.eyelids()
 }
 return {fps,begin,end,starts,frames,contacts,names,meshes,pose}
}
function detailLevel(height,last){
 const margin=last===-1?0:.09
 if(height>350*(1+(last===0?-margin:margin)))return 0
 return height>146*(1+(last===2?margin:-margin))?1:2
}
function createFacets(canvas,ground,data){
 const gl=canvas.getContext("webgl2",{alpha:true,premultipliedAlpha:true,powerPreference:"low-power",antialias:true})
 if(!gl)throw Error("WebGL 2 is unavailable")
 const program=gl.createProgram()
 function attach(kind,code){
  const shader=gl.createShader(kind)
  gl.shaderSource(shader,code)
  gl.compileShader(shader)
  if(!gl.getShaderParameter(shader,gl.COMPILE_STATUS))throw Error(gl.getShaderInfoLog(shader))
  gl.attachShader(program,shader)
  gl.deleteShader(shader)
 }
 attach(gl.VERTEX_SHADER,`#version 300 es
 precision highp float;
 layout(location=0) in vec3 bindPoint;
 layout(location=1) in uvec4 joint;
 layout(location=2) in vec4 weight;
 layout(location=3) in ivec2 eyelid;
 layout(std140) uniform Skin { mat3x4 bones[${data.names.length}]; };
 uniform float blink;
 uniform highp int style;
 uniform vec3 prop;
 uniform vec3 eye,rightAxis,upAxis,center;
 uniform vec2 scale;
 uniform float distanceTo;
 out vec3 position;
 void main(){
   vec4 base=vec4(bindPoint,1.);
   base.yz+=vec2(eyelid)*(blink/8192.);
   vec3 p=vec3(0.);
   for(int i=0;i<4;i++){
     p+=(base*bones[joint[i]])*weight[i];
   }
   if(style==3){p=prop+bindPoint*.066;}
   p.z=max(p.z,0.);
   vec3 d=p-center;
   float z=dot(d,eye);
   position=p;
   gl_Position=vec4(vec2(dot(d,rightAxis),dot(d,upAxis))*scale,-.31*z,1.-z/distanceTo);
 }`)
 attach(gl.FRAGMENT_SHADER,`#version 300 es
 precision highp float;
 in vec3 position;
 uniform vec3 eye,key,tint;
 uniform highp int style;
 uniform int eyes;
 out vec4 color;
 void main(){
   if(eyes!=0){
     vec3 iris=style==0?vec3(99.,102.,241.)/255.:vec3(1.);
     color=vec4(eyes==1?iris:vec3(1.)-iris,1.);
     return;
   }
   vec3 n=normalize(cross(dFdx(position),dFdy(position)));
   float top=n.z*.5+.5;
   float light=max(dot(n,key),0.);
   float edge=pow(1.-clamp(dot(n,eye),0.,1.),2.);
   if(style==3){
     color=vec4((tint/255.)*(.55+.45*light),1.);
     return;
   }
   float bounce=max(0.,dot(n,vec3(.45,.73,.52)));
   float shine=pow(max(dot(n,normalize(eye+key)),0.),15.);
   float ground=.85+.15*smoothstep(.0,.145,position.z);
   float tone=(.47+.236*top+.31*light+.143*bounce+.062*shine+.039*edge)*ground;
   if(style==1){
     float opacity=.10+.55*edge+.16*shine;
     float t=clamp(tone-.55+.36*edge+.1*shine,0.,.7);
     vec3 ghost=mix(vec3(99.,102.,241.)/255.,vec3(1.),t);
     color=vec4(ghost*opacity,opacity);
   }else if(style==2){
     float obsidian=(.009+.042*top+.084*light+.132*bounce+.062*shine+.064*edge)*ground;
     color=vec4(obsidian*vec3(.93,.964,1.),1.);
   }else{
     color=vec4(vec3(tone),1.);
   }
 }`)
 gl.linkProgram(program)
 if(!gl.getProgramParameter(program,gl.LINK_STATUS))throw Error(gl.getProgramInfoLog(program))
 gl.useProgram(program)
 const u={}
 for(const k of ["eye","key","center","rightAxis","upAxis","scale","distanceTo","style","eyes","blink","prop","tint"])u[k]=gl.getUniformLocation(program,k)
 const figure=new Figure({nv:0,names:data.names})
 const palette=gl.createBuffer()
 gl.bindBuffer(gl.UNIFORM_BUFFER,palette)
 gl.bufferData(gl.UNIFORM_BUFFER,figure.bones.byteLength,gl.DYNAMIC_DRAW)
 gl.uniformBlockBinding(program,gl.getUniformBlockIndex(program,"Skin"),0)
 gl.bindBufferBase(gl.UNIFORM_BUFFER,0,palette)
 const arrays=data.meshes.map(mesh=>{
  const array=gl.createVertexArray()
  gl.bindVertexArray(array)
  gl.bindBuffer(gl.ARRAY_BUFFER,gl.createBuffer())
  gl.bufferData(gl.ARRAY_BUFFER,mesh.vertices,gl.STATIC_DRAW)
  gl.vertexAttribPointer(0,3,gl.SHORT,true,16,0)
  gl.vertexAttribIPointer(1,4,gl.UNSIGNED_BYTE,16,6)
  gl.vertexAttribPointer(2,4,gl.UNSIGNED_BYTE,true,16,10)
  gl.vertexAttribIPointer(3,2,gl.BYTE,16,14)
  for(let i=0;i<4;i++)gl.enableVertexAttribArray(i)
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER,gl.createBuffer())
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER,mesh.indices,gl.STATIC_DRAW)
  return array
 })
 const toy=gl.createVertexArray(),points=[],faces=[]
 gl.bindVertexArray(toy)
 for(let i=0;i<10;i++){
  const a=i*Math.PI*2/5+(i>=5?Math.PI/5:0)
  points.push(.8944*Math.cos(a),.8944*Math.sin(a),i<5?.4472:-.4472)
 }
 points.push(0,0,1,0,0,-1)
 for(let i=0;i<5;i++){
  const j=(i+1)%5
  faces.push(10,i,j,i,i+5,j,i+5,j+5,j,11,j+5,i+5)
 }
 gl.bindBuffer(gl.ARRAY_BUFFER,gl.createBuffer())
 gl.bufferData(gl.ARRAY_BUFFER,new Float32Array(points),gl.STATIC_DRAW)
 gl.vertexAttribPointer(0,3,gl.FLOAT,false,0,0)
 gl.enableVertexAttribArray(0)
 gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER,gl.createBuffer())
 gl.bufferData(gl.ELEMENT_ARRAY_BUFFER,new Uint8Array(faces),gl.STATIC_DRAW)
 gl.vertexAttribI4ui(1,0,0,0,0)
 gl.vertexAttribI4i(3,0,0,0,0)
 gl.enable(gl.DEPTH_TEST)
 gl.clearColor(0,0,0,0)
 let automatic=-1
 let previous=null
 function pose(frame,live){
   if(figure.frame===frame&&live===previous)return
   figure.frame=frame
   previous=live
   const blink=data.pose(live?-1:frame-1,figure.bones)
   gl.uniform1f(u.blink,blink)
   gl.bufferSubData(gl.UNIFORM_BUFFER,0,figure.bones)
 }
 return function draw(state){
   const box=canvas.getBoundingClientRect()
   if(!box.width||!box.height)return
   const ratio=Math.min(2560/Math.max(box.width,box.height),Math.max(1.25,window.devicePixelRatio))
   const w=Math.max(2,Math.round(box.width*ratio)),h=Math.max(2,Math.round(box.height*ratio))
   if(canvas.width!==w||canvas.height!==h){
    canvas.width=w;canvas.height=h
    gl.viewport(0,0,w,h)
   }
   if(ground.width!==w||ground.height!==h){ground.width=w;ground.height=h}
   pose(state.frame,state.life)
   const view=viewFor(figure,state,w,h)
   automatic=detailLevel(.82*view.px,automatic)
   const level=state.detail==="auto"?automatic:Number(state.detail)
   const mesh=data.meshes[level]
   const theta=state.light*rad
   gl.uniform3f(u.key,.763*Math.sin(theta),-.763*Math.cos(theta),.646)
   gl.uniform3fv(u.eye,view.eye)
   gl.uniform3fv(u.center,view.center)
   gl.uniform3fv(u.rightAxis,view.right)
   gl.uniform3fv(u.upAxis,view.up)
   gl.uniform2f(u.scale,2*view.px/w,2*view.px/h)
   gl.uniform1f(u.distanceTo,view.distance)
   const style=document.body.dataset.style
   gl.clear(gl.COLOR_BUFFER_BIT|gl.DEPTH_BUFFER_BIT)
   gl.uniform1i(u.eyes,0)
   if(style==="ghost")ground.getContext("2d").clearRect(0,0,w,h)
   else shadow(ground,figure,view)
   if(state.life){
    const toys=floorMarks(ground,view,state.life)
    for(const {p,color} of toys){
     gl.bindVertexArray(toy)
     gl.uniform1i(u.style,3)
     gl.uniform3fv(u.prop,p)
     gl.uniform3fv(u.tint,color)
     gl.drawElements(gl.TRIANGLES,faces.length,gl.UNSIGNED_BYTE,0)
    }
   }
   gl.bindVertexArray(arrays[level])
   gl.uniform1i(u.style,{white:0,ghost:1,black:2}[style])
   if(style==="ghost"){
     gl.colorMask(false,false,false,false)
     gl.drawElements(gl.TRIANGLES,mesh.body*3,gl.UNSIGNED_SHORT,0)
     gl.colorMask(true,true,true,true)
     gl.depthFunc(gl.EQUAL)
     gl.enable(gl.BLEND)
     gl.blendFunc(gl.ONE,gl.ONE_MINUS_SRC_ALPHA)
   }
   const coat=style==="white"&&level===0?mesh.body-96:mesh.body
   gl.drawElements(gl.TRIANGLES,coat*3,gl.UNSIGNED_SHORT,0)
   if(style==="ghost"){
     gl.disable(gl.BLEND)
     gl.depthFunc(gl.LESS)
   }
   const mind=state.life?.motion==="moving_object"
   if(coat<mesh.body){
     gl.uniform1i(u.eyes,1)
     gl.drawElements(gl.TRIANGLES,(mesh.body-coat)*3,gl.UNSIGNED_SHORT,coat*6)
   }
   gl.uniform1i(u.eyes,mind?2:1)
   gl.drawElements(gl.TRIANGLES,(mesh.faces-mesh.body)*3,gl.UNSIGNED_SHORT,mesh.body*6)
   return mesh.faces
 }
}

function floorMarks(canvas,view,life){
 const ctx=canvas.getContext("2d"),cos=Math.cos(life.heading),sin=Math.sin(life.heading)
 const local=(x,y,z=0)=>[cos*(x-life.x)+sin*(y-life.y),cos*(y-life.y)-sin*(x-life.x),z]
 const wide=life.wide
 ctx.save()
 if(wide>.001){
  const px=Math.round(life.x),py=Math.round(life.y)
  ctx.fillStyle="#fafdfa"
  const spot=([x,y],r)=>{
   ctx.beginPath()
   ctx.ellipse(x,y,r,r*Math.max(.2,Math.abs(view.eye[2])),0,0,Math.PI*2)
   ctx.fill()
  }
  for(let i=-5;i<=5;i++)for(let j=-5;j<=5;j++){
   const p=local(px+i,py+j)
   const d=Math.hypot(p[0],p[1])
   if(d>=4)continue
   ctx.globalAlpha=wide*.6*ease(4,1,d)
   spot(view.project(p),Math.max(1.7,view.px*.016))
  }
  if(life.radius){
   const n=Math.ceil(life.radius*35)
   for(let i=0;i<n;i++){
    const a=i*2*Math.PI/n,p=local(life.radius*Math.sin(a),life.radius*Math.cos(a))
    const d=Math.hypot(p[0],p[1])
    if(d>4)continue
    ctx.globalAlpha=wide*.45*ease(4,1.4,d)
    spot(view.project(p),view.px*.012)
   }
  }
 }
 const toys=[]
 if(life.show)for(const {x:bx,y:by,lift,color:tint} of life.objects){
  const p=local(bx,by)
  if(Math.hypot(...p)>=3.9)continue
  ctx.save()
  const [x,y]=view.project(p)
  ctx.globalAlpha=1
  ctx.translate(x,y)
  ctx.scale(.109*view.px,(.034+.04*Math.abs(view.eye[2]))*view.px)
  const color=ctx.createRadialGradient(0,0,0,0,0,1)
  color.addColorStop(0,"rgba(33,44,49,"+(.61-.99*lift)+")")
  color.addColorStop(1,"rgba(33,44,49,0)")
  ctx.fillStyle=color;ctx.fillRect(-1,-1,2,2)
  toys.push({p:[p[0],p[1],.066+lift],color:tint})
  ctx.restore()
 }
 ctx.restore()
 return toys
}
