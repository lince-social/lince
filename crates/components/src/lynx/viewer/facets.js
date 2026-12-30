"use strict"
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
 layout(location=0) in vec3 p;
 uniform vec3 eye,rightAxis,upAxis,center;
 uniform vec2 scale;
 uniform float distanceTo;
 out vec3 position;
 void main(){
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
 for(const k of ["eye","key","center","rightAxis","upAxis","scale","distanceTo","style","eyes"])u[k]=gl.getUniformLocation(program,k)
 const figure=new Figure({nv:0,names:data.bones})
 const coords=new Float32Array(data.points.length*3)
 const mat=figure.bones
 const triangles=Uint16Array.from(data.faces.flat())
 const tracks=data.tracks??=new Float32Array(decodeBase64(data.motion).buffer)
 delete data.motion
 if(tracks.length!==library.frames*mat.length)throw Error("Missing animation frames")
 gl.bindBuffer(gl.ARRAY_BUFFER,gl.createBuffer())
 gl.bufferData(gl.ARRAY_BUFFER,coords.byteLength,gl.DYNAMIC_DRAW)
 gl.enableVertexAttribArray(0)
 gl.vertexAttribPointer(0,3,gl.FLOAT,false,0,0)
 gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER,gl.createBuffer())
 gl.bufferData(gl.ELEMENT_ARRAY_BUFFER,triangles,gl.STATIC_DRAW)
 gl.enable(gl.DEPTH_TEST)
 gl.clearColor(0,0,0,0)
 function pose(frame){
   if(figure.frame===frame)return
   figure.frame=frame
   mat.set(tracks.subarray((frame-1)*mat.length,frame*mat.length))
   for(let i=0;i<data.points.length;i++){
    const [x,y,z]=data.points[i]
    let a=0,b=0,c=0
    for(const [joint,weight] of data.weights[i]){
     const k=joint*12
     a+=(mat[k]*x+mat[k+1]*y+mat[k+2]*z+mat[k+3])*weight
     b+=(mat[k+4]*x+mat[k+5]*y+mat[k+6]*z+mat[k+7])*weight
     c+=(mat[k+8]*x+mat[k+9]*y+mat[k+10]*z+mat[k+11])*weight
    }
    coords[i*3]=a
    coords[i*3+1]=b
    coords[i*3+2]=c
   }
   gl.bufferSubData(gl.ARRAY_BUFFER,0,coords)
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
   gl.drawElements(gl.TRIANGLES,data.eyes*3,gl.UNSIGNED_SHORT,0)
   gl.uniform1i(u.eyes,1)
   gl.drawElements(gl.TRIANGLES,triangles.length-data.eyes*3,gl.UNSIGNED_SHORT,data.eyes*6)
   shadow(ground,figure,view)
   return data.faces.length
 }
}
