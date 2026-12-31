// Runs inside Chromium against painted SVG geometry and actual glyph bounds.
module.exports = function checkRenderedSvg(markup) {
  const svg = new DOMParser().parseFromString(markup, 'image/svg+xml').documentElement;
  // Measure in native drawing units. Chromium's rounded-rect stroke hit test
  // loses precision when a percentage-sized SVG falls back to a 300px probe.
  const native=svg.viewBox.baseVal;
  svg.style.width=`${native.width}px`;svg.style.height=`${native.height}px`;
  svg.style.maxWidth='none';svg.style.maxHeight='none';
  const holder=document.createElement('div');holder.style.cssText='position:absolute;left:-10000px;visibility:hidden';holder.append(svg);document.body.append(holder);
  try {
    const failures=[];
    const close=(a,b)=>Math.hypot(a.x-b.x,a.y-b.y)<.03;
    const rect=box=>({left:box.x,top:box.y,right:box.x+box.width,bottom:box.y+box.height});
    const inside=(p,r)=>p.x>r.left+.05&&p.x<r.right-.05&&p.y>r.top+.05&&p.y<r.bottom-.05;
    const hits=(a,b,r)=>{let lo=0,hi=1;for(const[start,delta,min,max]of[[a.x,b.x-a.x,r.left,r.right],[a.y,b.y-a.y,r.top,r.bottom]]){if(Math.abs(delta)<1e-9){if(start<min||start>max)return false;}else{const x=(min-start)/delta,y=(max-start)/delta;lo=Math.max(lo,Math.min(x,y));hi=Math.min(hi,Math.max(x,y));}}return lo<=hi;};
    const rgb=value=>(value.match(/[\d.]+/g)||[]).slice(0,3).map(Number);
    const luminance=color=>color.map(v=>v/255).map(v=>v<=.04045?v/12.92:((v+.055)/1.055)**2.4).reduce((sum,v,i)=>sum+v*[.2126,.7152,.0722][i],0);
    const contrast=(a,b)=>{const x=luminance(a),y=luminance(b);return(Math.max(x,y)+.05)/(Math.min(x,y)+.05);};
    const outlines=[...svg.querySelectorAll('[data-silhouette]')];
    svg.style.color='var(--sd-bg,#ffffff)';
    const background=rgb(getComputedStyle(svg).color),view=svg.viewBox.baseVal;
    for(const ink of svg.querySelectorAll('path,rect,circle,ellipse,text')){
      if(ink.closest('defs,mask,clipPath,pattern'))continue;
      const b=ink.getBBox();
      if(b.x<view.x-1||b.y<view.y-1||b.x+b.width>view.x+view.width+1||b.y+b.height>view.y+view.height+1)failures.push('painted feature outside viewBox');
    }
    // A transition may meet the gap between two dashes on a parallel
    // region. Test the full boundary, keeping the exact stroke width.
    for (const outline of outlines) {
      if (outline.closest('[data-shape="container"]')) outline.style.strokeDasharray='none';
    }
    // Each path is tested against many bodies and labels. Reject disjoint
    // bounds first and reuse Chromium's actual path samples. Retain the
    // original distance, step and endpoint conventions for every test.
    const paths=new Map();
    function crosses(path,box,step,body) {
      if (!paths.has(path)) paths.set(path,{
        box:rect(path.getBBox()),length:path.getTotalLength(),samples:[],
      });
      const {box:b,length,samples}=paths.get(path);
      if (b.right<box.left-1 || b.left>box.right+1 || b.bottom<box.top-1 || b.top>box.bottom+1) return false;
      for (let d=body?1:0; body?d<length-1:d<=length; d+=step) {
        // Bound the cache for large pinned coordinates. Half-pixel
        // samples are needed only for the small arrowhead outlines.
        const point=d<32768?(samples[2*d]??=path.getPointAtLength(d)):path.getPointAtLength(d);
        if (!body) {
          if (inside(point,box)) return true;
        } else if (point.x>=box.left-1 && point.x<=box.right+1
                   && point.y>=box.top-1 && point.y<=box.bottom+1
                   && body.isPointInFill(point)) return true;
      }
      return false;
    }
    const attached=point=>outlines.some(outline=>outline.isPointInStroke(new DOMPoint(point.x,point.y)));
    const shafts=[...svg.querySelectorAll('path.edge,path.flow')].map(path=>({path,id:path.dataset.edge,color:getComputedStyle(path).stroke,endpoints:[path.getPointAtLength(0),path.getPointAtLength(path.getTotalLength())]}));
    const heads=[...svg.querySelectorAll('[data-arrowhead]')].map(head=>{const n=head.getAttribute('d').match(/-?\d+(?:\.\d+)?/g).map(Number);return{id:head.dataset.edge,tip:{x:n[0],y:n[1]},base:{x:(n[2]+n[4])/2,y:(n[3]+n[5])/2},color:getComputedStyle(head).fill};});
    for(const port of svg.querySelectorAll('[data-port]')){
      const style=getComputedStyle(port);
      if(port.dataset.unusedPort){if(style.stroke==='none'||Number(port.getAttribute('r'))>3)failures.push(`unused port mark missing or oversized: ${port.dataset.port}`);}
      else if(style.fill!=='rgba(0, 0, 0, 0)')failures.push(`visible connected port dot: ${port.dataset.port}`);
    }
    for(const head of heads){if(!attached(head.tip))failures.push(`arrow tip detached: ${head.id}`);if(!shafts.some(shaft=>shaft.id===head.id&&shaft.color===head.color&&shaft.endpoints.some(p=>close(p,head.base))))failures.push(`arrow/shaft join or color: ${head.id}`);}
    for(const shaft of shafts)for(const point of shaft.endpoints)if(!attached(point)&&!heads.some(head=>head.id===shaft.id&&close(point,head.base)))failures.push(`detached shaft: ${shaft.id}`);
    const labels=[...svg.querySelectorAll('[data-label]')];
    // A short attachment mark must actually touch the labelled shaft, even
    // at a rounded bend. Check the painted curve, including dashed intervals.
    for(const stem of svg.querySelectorAll('.label-stem')){
      const label=stem.closest('[data-label]'),id=label.dataset.label;
      const dot=label.querySelector('.label-anchor');
      const a=stem.getPointAtLength(0),b=stem.getPointAtLength(stem.getTotalLength());
      if(!dot || !close(a,{x:dot.cx.baseVal.value,y:dot.cy.baseVal.value}) || label.dataset.knockout==='true'){
        failures.push('invalid attachment mark: '+id);
        continue;
      }
      const box=rect(dot.getBBox());
      if(!shafts.some(s=>s.id===id && crosses(s.path,box,1)))failures.push('mark misses shaft: '+id);
      const mark={left:Math.min(a.x,b.x,box.left)-1,right:Math.max(a.x,b.x,box.right)+1,
                  top:Math.min(a.y,b.y,box.top)-1,bottom:Math.max(a.y,b.y,box.bottom)+1};
      if(shafts.some(s=>s.id!==id && crosses(s.path,mark,1)))failures.push('mark meets other shaft: '+id);
      for(const head of svg.querySelectorAll('[data-arrowhead]'))if(crosses(head,mark,1))failures.push('mark meets arrow: '+id);
      for(const other of labels){
        const text=other.querySelector('text');
        if(text && hits(a,b,rect(text.getBBox())))failures.push('mark enters text: '+id);
      }
    }
    const planes = [...svg.querySelectorAll('[data-plane-background]')].map(p => rect(p.getBBox()));
    for (let i = 1; i < planes.length; i++) {
      if (planes[i].top <= planes[i-1].bottom) failures.push('stack planes out of order or overlapping');
    }
    if (planes.length) {
      // Follow the painted shaft through fillets. A path that comes back
      // to the same point in 16 px makes an inline caption look like an
      // endpoint. At a right angle these samples are over 11 px apart.
      const tips = [...svg.querySelectorAll('[data-arrowhead]')];
      for (const {path, id, endpoints} of shafts) {
        if (path.hasAttribute('stroke-dasharray')) {
          const length = path.getTotalLength();
          const samples = [];
          for (let d = 0; d <= length; d += 2) {
            const p = path.getPointAtLength(d);
            const previous = samples[(d / 2) % 8];
            if (previous && Math.hypot(p.x - previous.x, p.y - previous.y) < 3) {
              failures.push('stack connector doubles back: ' + id);
              break;
            }
            samples[(d / 2) % 8] = p;
          }
        }
        for (const [i, head] of heads.entries()) {
          if (head.id === id) continue;
          // Named ports can intentionally share the same short exit.
          if (endpoints.some(p => close(p, head.tip)) ||
              heads.some(h => h.id === id && close(h.tip, head.tip))) continue;
          const shape = tips[i];
          if (crosses(path, rect(shape.getBBox()), 1, shape)) {
            failures.push('stack connector runs through another arrowhead: ' + id + ' / ' + head.id);
          }
        }
      }
      const captions = labels.map(l => rect(l.querySelector('text').getBBox()));
      for (const [i, a] of captions.entries()) {
        for (const b of captions.slice(i + 1)) {
          if (a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top) {
            failures.push('overlapping captions on stack: ' + labels[i].dataset.label);
          }
        }
      }
    }
    for(const line of svg.querySelectorAll('[data-callout]')){
      const a=line.getPointAtLength(0),b=line.getPointAtLength(line.getTotalLength());
      for(const label of labels){const text=label.querySelector('text');if(text&&hits(a,b,rect(text.getBBox())))failures.push(`callout enters text: ${label.dataset.label}`);}
      for(const flow of svg.querySelectorAll('path.flow')){const badge=flow.parentElement.querySelector('text');if(badge&&hits(a,b,rect(badge.getBBox()))&&(badge.compareDocumentPosition(line)&Node.DOCUMENT_POSITION_FOLLOWING))failures.push('callout paints over flow step number');}
    }
    for(const label of labels){
      const text=label.querySelector('text');if(!text)continue;const box=rect(text.getBBox());
      for(const plane of svg.querySelectorAll('[data-plane-background]')){
        if(crosses(plane,box,1))failures.push(`plane border crosses label: ${label.dataset.label}`);
      }
      for(const shaft of shafts){
        if(label.dataset.knockout==='true' && shaft.id===label.dataset.label) continue;
        if(crosses(shaft.path,box,2)) failures.push(`connector enters label: ${label.dataset.label}`);
      }
    }
    for(const heading of svg.querySelectorAll('[data-plane-label]')){
      const box=rect(heading.getBBox());
      for(const shaft of shafts)if(crosses(shaft.path,box,1))failures.push(`connector crosses plane heading: ${heading.dataset.planeLabel}`);
      for(const head of svg.querySelectorAll('[data-arrowhead]'))if(crosses(head,box,.5))failures.push(`arrowhead crosses plane heading: ${heading.dataset.planeLabel}`);
    }
    for(const node of svg.querySelectorAll('[data-node]')){
      const body=node.querySelector('[data-silhouette]'),text=node.querySelector('text.node-title');if(!body)continue;
      if(text){const b=text.getBBox();if(![b.x,b.x+b.width].every(x=>[b.y,b.y+b.height].every(y=>body.isPointInFill(new DOMPoint(x,y)))))failures.push(`node title outside silhouette: ${node.dataset.node}`);}
      if(node.dataset.shape!=='container'){
        const box=rect(body.getBBox());
        for(const shaft of shafts)if(crosses(shaft.path,box,2,body))failures.push(`connector enters node silhouette: ${node.dataset.node}`);
      }
      if(node.dataset.shape==='queue'&&text){const box=body.getBBox();if(text.getBBox().x<box.x+36)failures.push(`queue title overlaps decoration: ${node.dataset.node}`);}
      const story=node.querySelector('[data-story-outline]');if(story){const length=story.getTotalLength();for(let i=0;i<=length;i+=Math.max(1,length/80))if(!body.isPointInStroke(story.getPointAtLength(i))){failures.push(`story silhouette differs: ${node.dataset.node}`);break;}}
      const style=getComputedStyle(body);
      // Initial states are a solid disk of ink, with no contrasting interior.
      const adjacent=node.dataset.shape==='initial'?background:rgb(style.fill);
      if(!node.classList.contains('context-node')&&contrast(rgb(style.stroke),adjacent)<2.99)failures.push(`node outline contrast below 3:1: ${node.dataset.node}`);
      if(text&&contrast(rgb(getComputedStyle(text).fill),node.classList.contains('context-node')?background:rgb(style.fill))<4.5)failures.push(`node text contrast below 4.5:1: ${node.dataset.node}`);
    }
    if(!svg.querySelector('desc')?.textContent.includes('Connections:'))failures.push('structured SVG description missing');
    return [...new Set(failures)];
  } finally {holder.remove();}
};
