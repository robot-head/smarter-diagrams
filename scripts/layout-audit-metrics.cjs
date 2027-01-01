// Measure proper intersections, shared shafts and opposite elbows separately.
module.exports = (layout, portKeys = {}) => {
 const routes=Object.values(layout.routes),epsilon=1e-6;
 const horizontal=(a,b)=>Math.abs(a.y-b.y)<epsilon,vertical=(a,b)=>Math.abs(a.x-b.x)<epsilon;
 const cross=(a,b,c,d)=>horizontal(a,b)&&vertical(c,d)?c.x>Math.min(a.x,b.x)+epsilon&&c.x<Math.max(a.x,b.x)-epsilon&&a.y>Math.min(c.y,d.y)+epsilon&&a.y<Math.max(c.y,d.y)-epsilon:vertical(a,b)&&horizontal(c,d)?cross(c,d,a,b):false;
 const overlap=(a,b,c,d)=>horizontal(a,b)&&horizontal(c,d)&&Math.abs(a.y-c.y)<epsilon?Math.min(Math.max(a.x,b.x),Math.max(c.x,d.x))-Math.max(Math.min(a.x,b.x),Math.min(c.x,d.x))>epsilon:vertical(a,b)&&vertical(c,d)&&Math.abs(a.x-c.x)<epsilon?Math.min(Math.max(a.y,b.y),Math.max(c.y,d.y))-Math.max(Math.min(a.y,b.y),Math.min(c.y,d.y))>epsilon:false;
 const collinear=(a,b,c)=>{
  if(horizontal(a,b)&&horizontal(b,c)&&(b.x-a.x)*(c.x-b.x)>=0)return true;
  if(vertical(a,b)&&vertical(b,c)&&(b.y-a.y)*(c.y-b.y)>=0)return true;
  const ac=Math.hypot(c.x-a.x,c.y-a.y);
  if(ac<=1e-7)return false;
  const perp=Math.abs((b.x-a.x)*(c.y-a.y)-(b.y-a.y)*(c.x-a.x))/ac;
  const dot=(b.x-a.x)*(c.x-b.x)+(b.y-a.y)*(c.y-b.y);
  return perp<epsilon&&dot>=0;
 };
 const coalesce=points=>{
  const out=[];
  for(const point of points){
   if(out.length&&Math.hypot(out.at(-1).x-point.x,out.at(-1).y-point.y)<1e-7)continue;
   while(out.length>=2&&collinear(out[out.length-2],out[out.length-1],point))out.pop();
   out.push(point);
  }
  return out;
 };
 const isBend=(a,b,c)=>{
  const l1=Math.hypot(b.x-a.x,b.y-a.y),l2=Math.hypot(c.x-b.x,c.y-b.y);
  if(l1<=1e-7||l2<=1e-7)return false;
  const crossNorm=Math.abs((b.x-a.x)*(c.y-b.y)-(b.y-a.y)*(c.x-b.x))/(l1*l2);
  const dotNorm=((b.x-a.x)*(c.x-b.x)+(b.y-a.y)*(c.y-b.y))/(l1*l2);
  return crossNorm>epsilon||dotNorm<-1+epsilon;
 };
 const coalesced=routes.map(r=>coalesce(r.points));
 // Two branches can have exactly one physical exit in common. Only their
 // first coalesced runs at that specific port are allowed to share ink.
 const sharedExit = (i, a, j, b) => {
   if (coalesced[i].length === 2 && coalesced[j].length === 2) return false;
   const keysAt = (r, k) => {
     const names = portKeys[routes[r].edge];
     const points = coalesced[r];
     if (!names) return [];
     const ends = [];
     for (const t of [0, 1]) {
       if (k !== (t ? points.length - 1 : 1)) continue;
       const origin = layout.ports[names[t]]?.point;
       const p = t ? points.at(-1) : points[0];
       if (origin && Math.hypot(p.x - origin.x, p.y - origin.y) < epsilon) ends.push(names[t]);
     }
     return ends;
   };
   const left = keysAt(i, a), right = keysAt(j, b);
   return left.filter(key => right.includes(key)).length === 1;
 };
 let sharedPortPairs=0,touchingElbowPairs=0;
 let totalBends=0,wireLength=0;
 let properCrossings=0,overlappingRoutePairs=0,maxDetourRatio=0,microJogCount=0,maxBendCount=0;
 for(let i=0;i<coalesced.length;i++){
  const p=coalesced[i];
  if(p.length<2)continue;
  const start=p[0],end=p.at(-1),direct=Math.abs(start.x-end.x)+Math.abs(start.y-end.y),length=p.slice(1).reduce((sum,b,j)=>sum+Math.hypot(b.x-p[j].x,b.y-p[j].y),0);
  if(direct>epsilon)maxDetourRatio=Math.max(maxDetourRatio,length/direct);
  let bends=0;
  for(let k=1;k+1<p.length;k++)if(isBend(p[k-1],p[k],p[k+1]))bends++;
  maxBendCount=Math.max(maxBendCount,bends);
  totalBends+=bends;
  wireLength+=length;
  if(p.length>=4){
   for(let k=1;k+2<p.length;k++){
    if(isBend(p[k-1],p[k],p[k+1])&&isBend(p[k],p[k+1],p[k+2])&&Math.hypot(p[k+1].x-p[k].x,p[k+1].y-p[k].y)<12-epsilon)microJogCount++;
   }
  }
  for(let j=i+1;j<coalesced.length;j++){
   const q=coalesced[j];let shared=false, port=false, touching=false;
   for(let a=1;a<p.length;a++)for(let b=1;b<q.length;b++){
     // At a false junction each of the four arms points in a different
     // direction. A deliberate fork has at least one arm in common.
     if(a+1<p.length&&b+1<q.length&&Math.abs(p[a].x-q[b].x)+Math.abs(p[a].y-q[b].y)<epsilon){
       const arms=new Set([p[a-1],p[a+1],q[b-1],q[b+1]].map(point=>{
         if(horizontal(p[a],point))return point.x>p[a].x?'E':'W';
         if(vertical(p[a],point))return point.y>p[a].y?'S':'N';
         return null;
       }));
       if(arms.size===4&&!arms.has(null))touching=true;
     }
     properCrossings+=Number(cross(p[a-1],p[a],q[b-1],q[b]));
     if(overlap(p[a-1],p[a],q[b-1],q[b])){
       if(sharedExit(i,a,j,b))port=true;
       else shared=true;
     }
   }
   sharedPortPairs+=Number(port);
   touchingElbowPairs+=Number(touching);
   overlappingRoutePairs+=Number(shared);
  }
 }
 const callouts=layout.labels.filter(l=>l.callout).map(l=>({feature:l.feature,text:l.text,centerToAnchorPx:Math.hypot(l.bounds.x-l.anchor.x,l.bounds.y-l.anchor.y)})).sort((a,b)=>b.centerToAnchorPx-a.centerToAnchorPx);
 // Visual review hints. A clear rectangle can still appear to label a
 // different arrow or float past the end of a very short run.
 const captionWarnings = [];
 for (const {feature, bounds:r, anchor:a, horizontal:h, knockout, callout} of layout.labels) {
   const owner = routes.findIndex(edge => edge.edge === feature);
   if (owner < 0 || knockout || callout) continue;
   const interrupts = coalesced.some((points, i) => i !== owner &&
     points.some((p, k) => k && cross(a, r, points[k-1], p)));
   if (interrupts) captionWarnings.push({feature, reason:'Intervening route'});
   const axis = h ? 'x' : 'y', normal = h ? 'y' : 'x';
   const span = h ? r.w : r.h;
   if (Math.abs(a[normal] - r[normal]) - (h ? r.h : r.w) / 2 <= 10) continue;
   const points = coalesced[owner];
   const supported = points.some((p, k) => {
     if (!k) return false;
     const q = points[k-1];
     if (Math.abs(p[normal]-a[normal]) + Math.abs(q[normal]-a[normal]) > epsilon) return false;
     const lo = Math.max(r[axis] - span / 2, Math.min(p[axis], q[axis]));
     const hi = Math.min(r[axis] + span / 2, Math.max(p[axis], q[axis]));
     return hi - lo >= span / 2 - epsilon;
   });
   if (!supported) captionWarnings.push({feature, reason:'Distant label on short run'});
 }
 return {properCrossings,overlappingRoutePairs,sharedPortPairs,touchingElbowPairs,maxDetourRatio,calloutCount:callouts.length,mostRemoteCallout:callouts[0]||null,microJogCount,maxBendCount,totalBends,wireLength,captionWarnings};
};
