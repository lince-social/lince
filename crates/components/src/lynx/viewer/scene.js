"use strict"
const between=(x,a,b)=>Math.max(a,Math.min(b,x))
const ease=(a,b,x)=>{const t=between((x-a)/(b-a),0,1);return t*t*(3-2*t)}
const dot=(a,b)=>a[0]*b[0]+a[1]*b[1]+a[2]*b[2]
const rad=Math.PI/180
function unpack(bytes){
 const data=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength)
 let i=0
 const take=n=>{const a=bytes.subarray(i,i+n);i+=n;return a}
 const u16=()=>{i+=2;return data.getUint16(i-2,true)}
 const u32=()=>{i+=4;return data.getUint32(i-4,true)}
 const f32=()=>{i+=4;return data.getFloat32(i-4,true)}
 const word=n=>new TextDecoder().decode(take(n)).split("\0")[0]
 const seq=(n,f)=>Array.from({length:n},f)
 const index=n=>Uint16Array.from(seq(n*3,u16))
 const version=word(4)
 if(version!=="LYX5"&&version!=="LYX4")throw Error("Unexpected Lince model")
 const boneCount=u16(),fps=u16(),first=seq(version==="LYX4"?10:11,u16)
 const optics=seq(10,f32)
 const [nv,nt,nr,nd,nf,ns,nk]=seq(7,u32)
 const names=seq(boneCount,()=>{const key=word(64);take(24);return key})
 const frames=first.at(-1)-1
 const tracks=new Float32Array(take(frames*boneCount*48).slice().buffer)
 const base=take(nv*6),faces=index(nt),roots=take(nr*16)
 const detail=take(nd*13),features=index(nf)
 const hair=seq(ns,()=>take(12+[3,5,9][bytes[i+2]]*6))
 const keys=seq(nk,u16),poses=take(nv*11*nk)
 if(i!==bytes.length||keys.at(-1)!==frames)throw Error("Incomplete animation")
 return {first,fps,frames,names,tracks,optics,base,faces,roots,detail,features,hair,keys,poses,nv,nt,nr,nd,nf,ns}
}
const vertexStart=`#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
uniform sampler2D uSkin,uBone;
uniform vec3 eye,rightAxis,upAxis,key,center;
uniform vec2 scale,screen;
uniform float distanceTo,px,tint,coverage,clay;
uniform int head;
out vec3 col;
out vec2 mask;
vec4 project(vec3 p){
 vec3 d=p-center;
 float z=dot(d,eye);
 float w=1.-z/distanceTo;
 return vec4(vec2(dot(d,rightAxis),dot(d,upAxis))*scale,-z*.31,w);
}
vec2 slope(vec3 v){
 vec2 a=vec2(dot(v,rightAxis),dot(v,upAxis));
 return vec2(-a.y,a.x)*inversesqrt(max(dot(a,a),.00000000001));
}
mat4x3 transform(int j){
 return transpose(mat3x4(texelFetch(uBone,ivec2(0,j),0),texelFetch(uBone,ivec2(1,j),0),texelFetch(uBone,ivec2(2,j),0)));
}
mat3x4 skin(int index){
 ivec2 q=ivec2((index%128)*3,index/128);
 return mat3x4(texelFetch(uSkin,q,0),texelFetch(uSkin,q+ivec2(1,0),0),texelFetch(uSkin,q+ivec2(2,0),0));
}
float ramp(float a,float b,float x){return clamp((x-a)/(b-a),0.,1.);}
float sq(float x){return x*x;}
float diffuse(vec3 n){return .825+.124*n.z+.22*max(0.,dot(key,n))+.047*(1.-abs(dot(n,eye)));}
float hairLight(vec3 p,vec3 n,vec3 t,float fold){
 return diffuse(n)*(.949+.137*(1.-sq(dot(key,t))))*(.752+.248*smoothstep(0.,.05,p.z))*(1.-.191*fold);
}
vec3 frost(float v,float warm){return vec3(1.023+.022*warm,.995,1.028-.052*warm)*v/255.;}
vec3 gypsum(vec3 n){return vec3(.77,.752,.695)*(.47+.46*max(0.,dot(n,key))+.17*n.z);}
`
const surfaceShader=`
layout(location=0) in vec3 rgb;
layout(location=1) in vec3 pigment;
void main(){
 mat3x4 k=skin(gl_VertexID);
 vec3 n=k[1].xyz;
 float fold=k[1].w,depth=pigment.x,silver=pigment.y,warm=pigment.z;
 float shell=ramp(.003,.022,depth);
 vec3 p=k[0].xyz+n*depth*(.063+.311*shell)*(1.-.705*fold)*(1.-clay);
 vec3 undercoat=frost(silver+14.*ramp(46.,105.,silver)*ramp(219.,151.,silver),warm);
 float lighting=hairLight(p,n,k[2].xyz,fold)*k[2].w;
 col=mix(rgb,undercoat,.849*shell)*(lighting*(.987-.13*shell));
 col=mix(col,gypsum(n)*k[2].w,clay);
 mask=vec2(0.,1.);
 gl_Position=project(p);
}`
const detailShader=`
layout(location=0) in vec3 point;
layout(location=1) in vec3 normal;
layout(location=2) in vec3 pigment;
layout(location=3) in vec2 link;
void main(){
 mat4x3 tx=transform(int(link.x));
 vec3 p=tx*vec4(point,1.);
 vec3 n=normalize(tx*vec4(normal,0.));
 int kind=int(link.y);
 vec3 halfVector=normalize(eye+key);
 float shine=max(0.,dot(halfVector,n));
 col=pigment*diffuse(n)*(.91+.09*smoothstep(.01,.13,p.z));
 if(kind==2)col+=vec3(.045*pow(shine,64.));
 if(kind==3)col+=vec3(.073*pow(shine,36.));
 if(kind==4)col=pigment*(.889+.17*diffuse(n))+vec3(.83,.92,1.)*(.78*pow(shine,486.)+.078*sq(1.-abs(dot(n,eye))));
 col=mix(col,gypsum(n),clay);
 mask=vec2(0.,1.);
 gl_Position=project(p+eye*(kind==4?.0011:.00068));
}`
const fiberShader=`
layout(location=0) in vec3 index;
layout(location=1) in vec2 weights;
layout(location=2) in vec4 shape;
layout(location=3) in vec4 dye;
layout(location=4) in vec4 seed;
layout(location=5) in vec2 fieldAB;
uniform vec4 optics;
uniform vec3 plum,violet;
vec3 glint(vec3 base,vec3 n,vec3 t,float tension,float pale,float enabled,float shade){
 float facing=dot(n,eye);
 float direct=ramp(-.018,.137,facing)*ramp(-.354,.448,dot(key,n));
 float scatter=ramp(-.132,.878,.614*fieldAB.x+.536*fieldAB.y+optics.w*tension);
 float angle=5.131*dot(t,eye)+3.817*dot(cross(n,eye),t)+1.12*fieldAB.y+1.183*facing;
 float band=max(.035,optics.z*(2.94+.71*pale));
 float aperture=ramp(1.-band,.974,cos(angle-.42));
 float offset=-.107+.231*pale+.066*shape.w;
 float incidence=.5*(dot(key,t)+dot(eye,t))-offset;
 float width=.136+optics.z*(.775+.444*pale);
 float lobe=1./(1.+sq(incidence/width));
 vec3 hue=mix(plum,violet,ramp(-.493,1.,sin(angle)));
 float strength=direct*sqrt(aperture)*scatter*optics.x*(.487+.553*lobe)*tint*enabled;
 return mix(base,sqrt(hue)*(159.+73.*lobe)*shade/255.,clamp(strength,0.,.94));
}
void main(){
 mat3x4 s=skin(int(index.x))*weights.x+skin(int(index.y))*weights.y+skin(int(index.z))*(1.-weights.x-weights.y);
 vec3 n=normalize(s[1].xyz),comb=normalize(s[2].xyz),p=s[0].xyz;
 float fold=s[1].w,stress=s[0].w,shade=s[2].w;
 float shift=seed.w,rnd=seed.x,pale=seed.z;
 float lengthM=shape.x*(1.-.663*fold);
 float lift=clamp(shape.z*(1.-.295*fold)+.118*(shift-.5),.03,.986);
 vec3 lateral=cross(n,comb);
 vec3 t=normalize(comb+lateral*(shape.w+.557*(rnd-.5)))*sqrt(1.-lift*lift)+n*lift;
 float amount=lengthM*(.864+.239*shift);
 p+=comb*smoothstep(.002,.03,lengthM)*.0032*(rnd-.5);
 vec3 bow=n*.058+lateral*.099*(pale-.5);
 float v=float(gl_VertexID/2)*.5;
 vec3 current=p+amount*(t*v+4.*v*(1.-v)*(bow+t*.032));
 float signX=gl_VertexID%2==0?-1.:1.;
 float radius=px*shape.y*mix(2.05,2.81,pale)/max(.225,coverage);
 float edge=radius*(1.17-.98*pow(v,1.79));
 float alpha=clamp(edge/.61,.19,.966);
 gl_Position=project(current);
 gl_Position.xy+=slope(t+4.*(1.-2.*v)*bow)*screen*max(.68,edge)*signX;
 if(dot(n,eye)<-.38)gl_Position=vec4(2.,2.,2.,1.);
 float tone=dye.x;
 bool coal=seed.y<dye.y;
 float dark=tone+13.7*ramp(39.,90.,tone)*ramp(235.,158.,tone);
 float white=smoothstep(.746,.862,pale)*ramp(.003,.014,lengthM)*ramp(61.,116.,dark);
 float value=clamp(dark+((coal?-44.:22.)+69.*(rnd-.5))*(1.-dye.z),13.,244.);
 float luma=hairLight(p,n,t,fold)*shade;
 float a=.411*dark+.389*value;
 float b=value*.893+.201*white*dark;
 float c=mix(value*(coal?.925:1.105),239.,white);
 col=frost((v<=.5?mix(a,b,2.*v):mix(b,c,2.*v-1.))*luma,dye.w);
 if(coal&&pale<optics.y&&white<.52)col=glint(col,n,t,stress,pale,smoothstep(0.,.85,v)*ramp(13.,57.,value)*(1.-white),luma);
 mask=vec2(signX,alpha);
}`
const filamentShader=`
layout(location=0) in vec3 point;
layout(location=1) in vec3 tangent;
layout(location=2) in vec3 pigment;
layout(location=3) in vec4 props;
void main(){
 mat4x3 tx=transform(int(props.x));
 float t=props.y;
 if(props.w>1.5)tx=mix(1.,0.,smoothstep(.031,.742,t))*transform(head)+smoothstep(.031,.742,t)*tx;
 vec3 p=tx*vec4(point,1.);
 vec3 d=tx*vec4(tangent,0.);
 gl_Position=project(p);
 float signX=sign(props.z);
 float w=abs(props.z)*px*(1.-.958*t*t);
 gl_Position.xy+=slope(d)*signX*screen*max(.64,w);
 col=pigment*(.872+.12*max(0.,key.z)+.083*t);
 mask=vec2(signX,clamp(w/.53,props.w>1.5?.21:.147,.985));
}`
const fragmentColor=`#version 300 es
precision highp float;
in vec3 col;
in vec2 mask;
out vec4 outColor;
void main(){
 float a=mask.y*(1.-smoothstep(.44,1.,abs(mask.x)));
 if(a<.072)discard;
 outColor=vec4(col,a);
}`

function generateSurface(m){
 const a=new Float32Array(m.nv*6)
 for(let i=0;i<a.length;i+=6){
  for(let k=0;k<3;k++)a[i+k]=m.base[i+k]/255
  a[i+3]=m.base[i+3]/5000
  a[i+4]=m.base[i+4]
  a[i+5]=m.base[i+5]/255
 }
 return a
}
function direction(out,n,x,y){
 x=x<<24>>24;y=y<<24>>24
 const z=127-Math.abs(x)-Math.abs(y)
 const d=Math.max(0,-z)
 x+=x>=0?-d:d;y+=y>=0?-d:d
 const inv=1/Math.sqrt(x*x+y*y+z*z)
 out[n]=x*inv;out[n+1]=y*inv;out[n+2]=z*inv
}
const short=(s,i)=>(s[i]+(s[i+1]<<8))<<16>>16
function generateFace(m){
 const a=new Float32Array(m.nd*11),d=m.detail
 for(let j=0;j<m.nd;j++){
  const k=j*13,t=j*11
  for(let i=0;i<3;i++){
   a[t+i]=short(d,k+i*2)/32767
   a[t+i+6]=d[k+8+i]/255
  }
  direction(a,t+3,d[k+6],d[k+7])
  a[t+9]=d[k+11];a[t+10]=d[k+12]
 }
 return a
}
function generateGroom(m){
 const a=new Float32Array(m.nr*19)
 const d=m.roots
 for(let j=0;j<m.nr;j++){
  const p=j*16,t=j*19
  const tri=(d[p]+d[p+1]*256)*3
  a[t]=m.faces[tri];a[t+1]=m.faces[tri+1];a[t+2]=m.faces[tri+2]
  a[t+3]=d[p+2]/255;a[t+4]=d[p+3]/255
  a[t+5]=d[p+4]/2500;a[t+6]=d[p+5]/470000
  a[t+7]=d[p+6]/255;a[t+8]=(d[p+7]<<24>>24)/89
  a[t+9]=d[p+10];a[t+10]=d[p+11]/255;a[t+11]=d[p+12]/255;a[t+12]=d[p+13]/255
  let q=(Math.imul(j,0x9e3779b9)+0x1478d4bf)>>>0
  q=Math.imul(q^(q>>>15),0x85ebca6b)
  q^=q>>>16
  for(let k=0;k<4;k++)a[t+13+k]=((q>>>(8*k))&255)/255
  a[t+17]=(d[p+8]<<24>>24)/49;a[t+18]=(d[p+9]<<24>>24)/49
 }
 return a
}
function generateDetails(m){
 const count=m.hair.reduce((n,x)=>n+(x.length-12)/6,0)
 const a=new Float32Array(count*2*13)
 const index=new Uint32Array((count-m.ns)*6)
 let v=0,h=0
 for(const d of m.hair){
  const n=(d.length-12)/6
  for(let i=0;i<n;i++){
   const r=i/(n-1)
   const x=12+i*6
   if(i>0)index.set([v-2,v-1,v,v,v-1,v+1],h),h+=6
   for(let j=0;j<2;j++){
    const k=13*v++
    for(let c=0;c<3;c++){
     const p=x+c*2
     a[k+c]=short(d,p)/32767
     a[k+c+3]=(short(d,p+(i===n-1?0:6))-short(d,p-(i===0?0:6)))/32767
     a[k+c+6]=(d[3+c]*Math.max(0,1-2*r)+d[6+c]*(1-Math.abs(2*r-1))+d[9+c]*Math.max(0,2*r-1))/255
    }
    a[k+9]=d[0];a[k+10]=r;a[k+11]=d[1]/360000*(j?-1:1)*1.42;a[k+12]=d[2]
   }
  }
 }
 return {a,index}
}
const blockers=[
 ["head",0,-483,641,102],["head",0,-565,593,65],["scruff",0,-366,555,125],
 ["bib",0,-321,427,93],["ribcage",0,-186,534,148],["ribcage",0,-177,426,138],
 ["abdomen",0,-43,493,146],["abdomen",0,121,500,143],["croup",0,277,545,148],
 ...["L","R"].flatMap((s,i)=>[
  ["triceps",93,-249,419,73],["radius",86,-243,313,58],["radius",85,-277,190,46],
  ["carpus",84,-288,93,44],["forepaw",84,-329,41,49],["femur",85,284,461,99],
  ["femur",91,217,376,78],["tibia",84,274,263,61],["hock",84,317,142,46],["hindpaw",84,290,43,52]
 ].map(([name,x,...rest])=>[name+"_"+s,i?-x:x,...rest]))
]
function updateShade(a,nv,joint,key){
 const bounds=new Float32Array(blockers.length*4)
 blockers.forEach(([name,x,y,z,r],i)=>{
  bounds.set(joint(name,x*.001,y*.001,z*.001),i*4)
  bounds[i*4+3]=r*.001
 })
 for(let i=0;i<nv*12;i+=12){
  const px=a[i],py=a[i+1],pz=a[i+2],nx=a[i+4],ny=a[i+5],nz=a[i+6]
  let o=0,s=0
  for(let j=0;j<bounds.length;j+=4){
   const x=bounds[j]-px,y=bounds[j+1]-py,z=bounds[j+2]-pz,r=bounds[j+3]
   const l=x*x+y*y+z*z
   if(l>.396)continue
   const d=nx*x+ny*y+nz*z
   if(d<-.699*r)continue
   const t=x*key[0]+y*key[1]+z*key[2],l1=Math.sqrt(l)
   o+=ease(-.63*r,l1,d)*r*r/(r*r+l)*ease(.624,.145,l1)
   if(t>.361*r){
    const h=r+.274*t
    s=Math.max(s,ease(h*h,.329*r*r,l-t*t)*ease(-r*.438,r*.194,d)*ease(.36*r,r,t))
   }
  }
  a[i+11]=(1-.559*o/(.86+o))*(1-s*(.043+.184*Math.max(0,nx*key[0]+ny*key[1]+nz*key[2])))
 }
}
class Figure {
 constructor(m){
  this.m=m
  this.rows=new Float32Array(128*12*Math.ceil(m.nv/128))
  this.shapes=new Map()
  this.bones=new Float32Array(m.names.length*12)
  this.frame=-1
  this.sun=NaN
  this.joint=this.joint.bind(this)
 }
 joint(name,x,y,z){
  const i=this.m.names.indexOf(name)*12,b=this.bones
  const t=k=>b[k]*x+b[k+1]*y+b[k+2]*z+b[k+3]
  return [t(i),t(i+4),t(i+8)]
 }
 sample(ix){
  const m=this.m,poses=m.poses
  if(this.shapes.has(ix))return this.shapes.get(ix)
  if(this.shapes.size>=6)this.shapes.delete(this.shapes.keys().next().value)
  let a=new Float32Array(12*m.nv)
  let j=ix*m.nv*11
  for(let i=0;i<a.length;i+=12,j+=11){
   a[i]=short(poses,j)/8192;a[i+1]=short(poses,j+2)/8192;a[i+2]=short(poses,j+4)/8192
   a[i+3]=(poses[j+10]&15)/15
   direction(a,i+4,poses[j+6],poses[j+7])
   a[i+7]=(poses[j+10]>>4)/15
   direction(a,i+8,poses[j+8],poses[j+9])
   a[i+11]=1
  }
  this.shapes.set(ix,a)
  return a
 }
 pose(frame,light,ambient=true){
  const m=this.m,a=this.rows,f=between(frame,1,m.frames)
  const theta=light*rad
  this.key=[Math.sin(theta)*.763,-Math.cos(theta)*.763,.646]
  if(f===this.frame&&light===this.sun&&ambient===this.ambient)return false
  this.sun=light;this.ambient=ambient
  if(f!==this.frame){
   const stride=this.bones.length,l=(Math.floor(f)-1)*stride,r=(Math.ceil(f)-1)*stride,j=f%1
   for(let i=0;i<stride;i++)this.bones[i]=m.tracks[l+i]*(1-j)+m.tracks[r+i]*j
   let k=0
   while(m.keys[k+1]<f)k++
   const span=m.keys[k+1]-m.keys[k]
   const u=(f-m.keys[k])/span
   const x=this.sample(k),y=this.sample(k+1)
   for(let i=0;i<x.length;i++)a[i]=x[i]+u*(y[i]-x[i])
   this.frame=f
  }
  if(ambient)updateShade(a,m.nv,this.joint,this.key)
  else for(let i=11;i<m.nv*12;i+=12)a[i]=1
  return true
 }
}
function viewFor(figure,state,w,h){
 const live=state.life,wide=state.focus==="body"?(live?.wide||0):0
 const a=state.yaw*rad-(live?.heading||0),b=between(state.pitch*rad+wide*.32,-1.5,1.5)
 const eye=[Math.sin(a)*Math.cos(b),-Math.cos(a)*Math.cos(b),Math.sin(b)]
 const right=[Math.cos(a),Math.sin(a),0],up=[-Math.sin(a)*Math.sin(b),Math.cos(a)*Math.sin(b),Math.cos(b)]
 let center=[0,-.03,.419],span=1.57,height=.987,distance=5.44
 const angle=Math.abs(Math.sin(a))
 const vertical=Math.abs(Math.sin(b))
 const clip=state.clip
 if(clip==="swat"){center=[0,-.114,.409];span=1.842;height=1.012}
 if(clip==="leap"){center=[0,-.052,.615];span=2.161;height=1.389}
 if(clip==="reach"){center=[0,-.116,.787];span=1.91;height=1.79}
 if(clip==="sit"||clip==="seated"){center=[0,.029,.501];span=1.535;height=1.182}
 if(clip==="rest"){center=[0,-.078,.31];span=1.691;height=.829}
 if(clip==="lie"||clip==="rise"){center=[0,-.078,.403];span=1.722;height=1.031}
 if(clip==="approach"){center=[0,-.057,.424];span=1.56;height=1.014}
 if(clip==="all"){center=[0,-.08,.684];span=2.187;height=1.732}
 if(clip==="stride"||clip==="snow"){center=[0,-.013,.408];span=1.596;height=.966}
 if(live){
  const f=state.frame
  const pulse=(a,b)=>ease(a,a+(b-a)*.33,f)*ease(b,b-(b-a)*.33,f)
  const swat=pulse(145,169),leap=pulse(169,201),sit=pulse(345,407),reach=pulse(407,451)
  const down=ease(201,234,f)*ease(345,312,f)
  center=[0,-.038-.07*swat-.025*reach-.045*down,.43+.19*leap+.323*reach+.084*sit-.116*down]
  span=1.625+.204*swat+.58*leap+.28*reach+.061*down+2*wide
  height=1.09+.39*leap+.791*reach+.166*sit-.19*down+.72*wide
  distance+=2.8*wide
 }
 const width=span*(.66+.34*angle)
 height+=Math.max(0,span-height)*vertical*(.53+.47*Math.abs(Math.cos(a)))
 let px=Math.min(w/width,h/height)*.953
 if(state.focus==="head"){
  center=figure.joint("head",0,-.514,.642)
  px=Math.min(w/.681,h/.578)
  distance=2.42
 }
 if(state.focus==="shoulder"){
  center=figure.joint("ribcage",0,-.219,.507)
  px=Math.min(w/.862,h/.682)
  distance=3.11
 }
 if(state.lens){
  const [zoom,yaw,tilt,mm,cx,cy]=state.lens
  const base=state.vertical?[512,768]:[768,512]
  px=Math.min(w/base[0],h/base[1])*zoom*1000
  distance=mm*768/(36000*zoom)
  center=[0,0,.421].map((x,i)=>x+right[i]*(base[0]/2-cx)/zoom/1000+up[i]*(cy-base[1]/2)/zoom/1000)
 }
 px*=state.zoom
 center=center.map((x,i)=>x-(right[i]*state.dx*w-up[i]*state.dy*h)/px)
 function project(p){
  const d=p.map((x,i)=>x-center[i])
  const s=px/(1-dot(d,eye)/distance)
  return [w*.5+dot(d,right)*s,h*.5-dot(d,up)*s]
 }
 return {center,eye,right,up,px,distance,project}
}
function shadow(canvas,figure,view){
 const c=canvas.getContext("2d")
 c.clearRect(0,0,canvas.width,canvas.height)
 const loc=figure.joint
 const areas=[["pelvis",0,.272,.399,.353,.106,.258,.772],["chest",0,-.259,.353,.356,.13,.31,.735],["spine",0,0,.365,.492,.141,.211,.75]]
 for(const side of ["L","R"]){
  const x=side==="L"?.084:-.084
  areas.push(["forepaw_"+side,x,-.328,.015,.151,.053,.56,.136],["hindpaw_"+side,x,.278,.015,.151,.053,.56,.136])
 }
 for(const [name,x,y,z,a,b,p,t] of areas){
  const [u,v,h]=loc(name,x,y,z),[cx,cy]=view.project([u,v,0])
  const r=view.px*a*(1+Math.max(h,0)*.71)
  const s=view.px*b*(.678+Math.abs(view.eye[2])*.81)
  const opacity=p*ease(t,0,h)
  if(opacity<.001)continue
  c.save()
  c.translate(cx,cy);c.scale(r,s)
  const fade=c.createRadialGradient(0,0,0,0,0,1)
  fade.addColorStop(0,"rgba(24,32,39,"+opacity+")")
  fade.addColorStop(.45,"rgba(34,40,50,"+(opacity*.46)+")")
  fade.addColorStop(1,"rgba(46,54,61,0)")
  c.fillStyle=fade;c.fillRect(-1,-1,2,2)
  c.restore()
 }
}
function createStage(canvas,ground,m){
 const gl=canvas.getContext("webgl2",{alpha:true,premultipliedAlpha:true,powerPreference:"low-power",antialias:true})
 if(!gl)throw Error("WebGL 2 is unavailable")
 const figure=new Figure(m)
 function shader(kind,src){
  const obj=gl.createShader(kind)
  gl.shaderSource(obj,src);gl.compileShader(obj)
  if(!gl.getShaderParameter(obj,gl.COMPILE_STATUS))throw Error(gl.getShaderInfoLog(obj))
  return obj
 }
 function tex(channel,w,h){
  const texture=gl.createTexture()
  gl.activeTexture(gl.TEXTURE0+channel)
  gl.bindTexture(gl.TEXTURE_2D,texture)
  for(const key of [gl.TEXTURE_MIN_FILTER,gl.TEXTURE_MAG_FILTER])gl.texParameteri(gl.TEXTURE_2D,key,gl.NEAREST)
  gl.texStorage2D(gl.TEXTURE_2D,1,gl.RGBA32F,w,h)
  return data=>{
   gl.activeTexture(gl.TEXTURE0+channel)
   gl.bindTexture(gl.TEXTURE_2D,texture)
   gl.texSubImage2D(gl.TEXTURE_2D,0,0,0,w,h,gl.RGBA,gl.FLOAT,data)
  }
 }
 const uploadSkin=tex(0,384,Math.ceil(m.nv/128)),uploadBone=tex(1,3,m.names.length)
 const frag=shader(gl.FRAGMENT_SHADER,fragmentColor)
 function batch(vs,items,layout,indices){
  const program=gl.createProgram()
  const vert=shader(gl.VERTEX_SHADER,vertexStart+vs)
  gl.attachShader(program,vert);gl.attachShader(program,frag)
  gl.linkProgram(program)
  if(!gl.getProgramParameter(program,gl.LINK_STATUS))throw Error(gl.getProgramInfoLog(program))
  gl.deleteShader(vert)
  const vao=gl.createVertexArray()
  gl.bindVertexArray(vao)
  function bind(target,data){
   gl.bindBuffer(target,gl.createBuffer())
   gl.bufferData(target,data,gl.STATIC_DRAW)
  }
  bind(gl.ARRAY_BUFFER,items)
  const stride=layout.reduce((a,b)=>a+b,0)*4
  let start=0
  layout.forEach((length,i)=>{
   gl.enableVertexAttribArray(i)
   gl.vertexAttribPointer(i,length,gl.FLOAT,false,stride,start)
   if(!indices)gl.vertexAttribDivisor(i,1)
   start+=4*length
  })
  if(indices)bind(gl.ELEMENT_ARRAY_BUFFER,indices)
  gl.useProgram(program)
  const loc=key=>gl.getUniformLocation(program,key)
  const uniform={}
  for(const name of ["eye","upAxis","rightAxis","center","key","scale","screen","px","distanceTo","clay","tint","coverage"])uniform[name]=loc(name)
  gl.uniform1i(loc("uSkin"),0);gl.uniform1i(loc("uBone"),1)
  gl.uniform1i(loc("head"),m.names.indexOf("head"))
  gl.uniform4fv(loc("optics"),m.optics.slice(0,4))
  gl.uniform3fv(loc("plum"),m.optics.slice(4,7));gl.uniform3fv(loc("violet"),m.optics.slice(7))
  return (view,state,count)=>{
   gl.useProgram(program)
   gl.bindVertexArray(vao)
   const u=uniform
   gl.uniform3fv(u.eye,view.eye)
   gl.uniform3fv(u.rightAxis,view.right)
   gl.uniform3fv(u.upAxis,view.up)
   gl.uniform3fv(u.center,view.center)
   gl.uniform3fv(u.key,figure.key)
   gl.uniform2f(u.scale,2*view.px/canvas.width,2*view.px/canvas.height)
   gl.uniform2f(u.screen,2/canvas.width,2/canvas.height)
   gl.uniform1f(u.px,view.px)
   gl.uniform1f(u.distanceTo,view.distance)
   gl.uniform1f(u.coverage,count/m.nr)
   gl.uniform1f(u.clay,state.coat==="clay"?1:0)
   gl.uniform1f(u.tint,state.sheen)
   if(indices)gl.drawElements(gl.TRIANGLES,indices.length,indices instanceof Uint16Array?gl.UNSIGNED_SHORT:gl.UNSIGNED_INT,0)
   else gl.drawArraysInstanced(gl.TRIANGLE_STRIP,0,6,count)
  }
 }
 const surface=batch(surfaceShader,generateSurface(m),[3,3],m.faces)
 const face=batch(detailShader,generateFace(m),[3,3,3,2],m.features)
 const coat=batch(fiberShader,generateGroom(m),[3,2,4,4,4,2])
 const strands=generateDetails(m)
 const extras=batch(filamentShader,strands.a,[3,3,3,4],strands.index)
 gl.deleteShader(frag)
 gl.enable(gl.DEPTH_TEST)
 gl.disable(gl.CULL_FACE)
 gl.blendFuncSeparate(gl.SRC_ALPHA,gl.ONE_MINUS_SRC_ALPHA,gl.ONE,gl.ONE_MINUS_SRC_ALPHA)
 const ext=gl.getExtension("WEBGL_debug_renderer_info")
 const slow=ext&&/swiftshader|llvmpipe|software/i.test(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL))
 let previousSize=0
 return function draw(state,dynamic){
  const r=canvas.getBoundingClientRect()
  if(!r.width||!r.height)return
  const hi=state.quality==="high"
  const fast=state.quality==="fast"
  const cap=fast?860:hi?2450:dynamic?(slow?740:1450):2010
  const density=Math.min(cap/Math.max(r.width,r.height),Math.max(hi?1.65:1,window.devicePixelRatio))
  const w=Math.max(2,Math.round(density*r.width)),h=Math.max(2,Math.round(density*r.height))
  if(canvas.width!==w||canvas.height!==h){
   canvas.width=w;canvas.height=h
   gl.viewport(0,0,w,h)
  }
  if(ground.width!==w||ground.height!==h){ground.width=w;ground.height=h}
  if(figure.pose(state.frame,state.light,!fast)){
   uploadSkin(figure.rows);uploadBone(figure.bones)
  }
  const view=viewFor(figure,state,w,h)
  const count=hi?m.nr:Math.min(m.nr,Math.round(m.nr*between((dynamic?(slow?.00039:.00079):.00159)*view.px,.183,fast?.286:1)))
  gl.clearColor(0,0,0,0)
  gl.clear(gl.COLOR_BUFFER_BIT|gl.DEPTH_BUFFER_BIT)
  gl.disable(gl.BLEND)
  surface(view,state,count);face(view,state,count)
  if(state.coat!=="clay"){
   gl.enable(gl.BLEND)
   coat(view,state,count);extras(view,state,count)
  }
  shadow(ground,figure,view)
  if(previousSize!==w){
   const error=gl.getError()
   if(error!==gl.NO_ERROR)throw Error("Drawing error "+error)
   previousSize=w
  }
  return count
 }
}
