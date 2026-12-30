"use strict"
function unpackFacets(bytes){
 const data=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength)
 let offset=0
 const take=count=>{
  const result=bytes.subarray(offset,offset+count)
  offset+=count
  if(result.length!==count)throw Error("Incomplete lynx data")
  return result
 }
 const byte=()=>data.getUint8(offset++)
 const word=()=>{offset+=2;return data.getUint16(offset-2,true)}
 const float=()=>{offset+=4;return data.getFloat32(offset-4,true)}
 const decoder=new TextDecoder()
 if(decoder.decode(take(4))!=="LXF1")throw Error("Unknown lynx format")
 const fps=word(),count=word(),lods=word(),marks=word(),begin=word(),end=word(),steps=word()
 const starts=Array.from({length:marks},word),frames=starts.at(-1)
 const contacts=Array.from({length:steps},float)
 const travel=Array.from({length:frames-starts.at(-2)+1},float)
 const lids=take(frames+1).slice()
 const tracks=[],names=[],meshes=[]
 for(let j=0;j<count;j++){
  const n=byte(),width=byte(),keys=word()
  const x=float(),y=float(),z=float()
  names.push(decoder.decode(take(n)))
  const stride=width+1
  const samples=new Int16Array(keys*stride)
  for(let base=0;base<keys;base+=8){
   for(let c=0;c<stride;c++){
    const bits=byte()
    if(bits>16)throw Error("Invalid curve encoding")
    const mask=(1<<bits)-1
    let available=0,buffer=0
    for(let r=base;r<base+8;r++){
     while(available<bits){
      buffer|=byte()<<available
      available+=8
     }
     const ix=r*stride+c,code=buffer&mask
     if(r<keys)samples[ix]=(r?samples[ix-stride]:0)+((code>>1)^-(code&1))
     buffer>>>=bits
     available-=bits
    }
   }
  }
  if(!(width===7||width===10)||keys<2||samples[0]!==0||samples[samples.length-stride]!==frames)throw Error("Invalid joint keys")
  tracks.push({x,y,z,stride,samples,at:-1,curve:new Float32Array(4*width)})
 }
 for(let i=0;i<lods;i++){
  const count=word(),faces=word(),body=word()
  meshes.push({count,faces,body,vertices:take(count*16).slice(),indices:take(faces*6).slice()})
 }
 if(offset!==bytes.length||lods!==3||marks!==11||end-begin!==Math.round(contacts.at(-1)))throw Error("Unexpected animation layout")
 return {fps,begin,end,starts,frames,contacts,travel,lids,tracks,names,meshes}
}
function fitInterval(bone,frame){
 const {samples:k,stride:s,curve}=bone
 const last=k.length-s
 let a=bone.at
 if(a>=0&&frame>=k[a+s]&&a+2*s<=last&&frame<k[a+2*s])a+=s
 else{
  let lo=0,hi=last/s
  while(hi-lo>1){
   const m=(hi+lo)>>1
   if(k[m*s]>frame)hi=m
   else lo=m
  }
  a=lo*s
 }
 bone.at=a
 const b=a+s,h=k[b]-k[a]
 const before=a>0?k[a]-k[a-s]:0,after=b<last?k[b+s]-k[b]:0
 for(let i=1,q=0;i<s;i++,q+=4){
  const from=k[a+i],to=k[b+i],delta=to-from
  const left=before?((from-k[a-s+i])*h*h/before+delta*before)/(before+h):0
  const right=after?((k[b+s+i]-to)*h*h/after+delta*after)/(after+h):0
  curve[q]=from
  curve[q+1]=left
  curve[q+2]=3*delta-2*left-right
  curve[q+3]=left+right-2*delta
 }
}
function samplePose(data,frame,mat,v){
 const f=between(frame,0,data.frames)
 for(let j=0,i=0;j<data.tracks.length;j++,i+=12){
  const bone=data.tracks[j]
  const {samples,stride,curve}=bone
  if(bone.at<0||f<samples[bone.at]||f>=samples[bone.at+stride])fitInterval(bone,f)
  const a=bone.at,t=(f-samples[a])/(samples[a+stride]-samples[a])
  for(let k=0,r=0;r<curve.length;r+=4,k++)v[k]=curve[r]+t*(curve[r+1]+t*(curve[r+2]+t*curve[r+3]))
  const w=v[3],x=v[4],y=v[5],z=v[6]
  const d=2/(w*w+x*x+y*y+z*z)
  const sx=stride===8?1:1+v[7]/16384,sy=stride===8?1:1+v[8]/16384,sz=stride===8?1:1+v[9]/16384
  mat[i]=(1-d*(y*y+z*z))*sx
  mat[i+1]=d*(x*y-w*z)*sy
  mat[i+2]=d*(x*z+w*y)*sz
  mat[i+4]=d*(x*y+w*z)*sx
  mat[i+5]=(1-d*(x*x+z*z))*sy
  mat[i+6]=d*(y*z-w*x)*sz
  mat[i+8]=d*(x*z-w*y)*sx
  mat[i+9]=d*(y*z+w*x)*sy
  mat[i+10]=(1-d*(x*x+y*y))*sz
  for(let k=0,b=i;k<3;k++,b+=4)mat[b+3]=v[k]/16384-mat[b]*bone.x-mat[b+1]*bone.y-mat[b+2]*bone.z
 }
 const k=Math.min(data.frames-1,Math.floor(f))
 return (data.lids[k]+(data.lids[k+1]-data.lids[k])*(f-k))/255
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
   p.z=max(p.z,0.);
   vec3 d=p-center;
   float z=dot(d,eye);
   position=p;
   gl_Position=vec4(vec2(dot(d,rightAxis),dot(d,upAxis))*scale,-.31*z,1.-z/distanceTo);
 }`)
 attach(gl.FRAGMENT_SHADER,`#version 300 es
 precision highp float;
 in vec3 position;
 uniform vec3 eye,key;
 uniform int style;
 uniform bool eyes;
 out vec4 color;
 void main(){
   if(eyes){
     color=style==2 ? vec4(1.) : vec4(0.,0.,0.,1.);
     return;
   }
   vec3 n=normalize(cross(dFdx(position),dFdy(position)));
   float top=n.z*.5+.5;
   float light=max(dot(n,key),0.);
   float edge=pow(1.-clamp(dot(n,eye),0.,1.),2.);
   float bounce=max(0.,dot(n,vec3(.45,.73,.52)));
   float shine=pow(max(dot(n,normalize(eye+key)),0.),15.);
   float ground=.85+.15*smoothstep(.0,.145,position.z);
   float tone=(.47+.236*top+.31*light+.143*bounce+.062*shine+.039*edge)*ground;
   if(style==1){
     float opacity=.39+.21*light+.28*edge+.10*shine;
     vec3 ice=mix(vec3(.57,.835,1.),vec3(.984,1.,1.),clamp(tone*1.68-.73,0.,1.));
     ice+=vec3(-.08,.06,.16)*edge+vec3(.05)*shine;
     color=vec4(min(vec3(1.),ice)*opacity,opacity);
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
 for(const k of ["eye","key","center","rightAxis","upAxis","scale","distanceTo","style","eyes","blink"])u[k]=gl.getUniformLocation(program,k)
 const figure=new Figure({nv:0,names:data.names})
 const scratch=new Float32Array(10)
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
 gl.enable(gl.DEPTH_TEST)
 gl.clearColor(0,0,0,0)
 let automatic=-1
 function pose(frame){
   if(figure.frame===frame)return
   figure.frame=frame
   const blink=samplePose(data,frame-1,figure.bones,scratch)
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
   pose(state.frame)
   const view=viewFor(figure,state,w,h)
   automatic=detailLevel(.82*view.px,automatic)
   const level=state.detail==="auto"?automatic:Number(state.detail)
   const mesh=data.meshes[level]
   gl.bindVertexArray(arrays[level])
   const theta=state.light*rad
   gl.uniform3f(u.key,.763*Math.sin(theta),-.763*Math.cos(theta),.646)
   gl.uniform3fv(u.eye,view.eye)
   gl.uniform3fv(u.center,view.center)
   gl.uniform3fv(u.rightAxis,view.right)
   gl.uniform3fv(u.upAxis,view.up)
   gl.uniform2f(u.scale,2*view.px/w,2*view.px/h)
   gl.uniform1f(u.distanceTo,view.distance)
   gl.uniform1i(u.style,{white:0,ice:1,black:2}[document.body.dataset.style])
   gl.clear(gl.COLOR_BUFFER_BIT|gl.DEPTH_BUFFER_BIT)
   gl.uniform1i(u.eyes,0)
   gl.drawElements(gl.TRIANGLES,mesh.body*3,gl.UNSIGNED_SHORT,0)
   gl.uniform1i(u.eyes,1)
   gl.drawElements(gl.TRIANGLES,(mesh.faces-mesh.body)*3,gl.UNSIGNED_SHORT,mesh.body*6)
   shadow(ground,figure,view)
   return mesh.faces
 }
}
