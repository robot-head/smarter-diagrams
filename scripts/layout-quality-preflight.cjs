// Cheap native triage of every fresh seed before browser painting/review.
require('./layout-audit-metrics-test.cjs');
const fs=require('node:fs'),path=require('node:path'),{spawnSync}=require('node:child_process');
const root=path.resolve(__dirname,'..'),out=path.join(root,'artifacts/layout-quality/preflight'),seen=new Set(),results=[];
const {binary}=require('./layout-binaries.cjs').build();
// A cyclic containment record must not erase a component or create
// implicit nodes when the benchmark emits the surviving connections.
{
 const assert = require('node:assert/strict');
 const {lowerNmtsToDiagram, verifyDrawing} = require('./benchmark-nmts.cjs');
 const input = lowerNmtsToDiagram([path.join(root,'tests/fixtures/containment-cycle.txtpb')]);
 assert.equal(input.entityCount, 3);
 assert.equal(input.edgeCount, 1);
 assert.match(input.source, /a\.b -> c/);
 const run = spawnSync(binary, [], {input:input.source,encoding:'utf8',timeout:8000});
 assert.equal(run.status,0,run.stderr || run.error?.message);
 verifyDrawing({ok:true,stdout:run.stdout},input);
 assert.throws(()=>verifyDrawing({ok:true,stdout:run.stdout.replace('data-node=', 'data-missing=')},input), /Incomplete drawing/);
}
fs.mkdirSync(out,{recursive:true});
for(const seeds of require('./layout-quality-seeds.cjs'))for(const c of require('./layout-exploration-cases.cjs')({seeds}).cases){
 if(seen.has(c.source))continue;seen.add(c.source);
 const run=spawnSync(binary,['--format','json'],{input:c.source,encoding:'utf8',timeout:8000,maxBuffer:8*1024*1024});
 const r={id:c.id};if(run.status!==0)r.error=run.stderr||String(run.error||run.signal);else{r.metrics=require('./layout-audit-metrics.cjs')(JSON.parse(run.stdout));if(r.metrics.overlappingRoutePairs)r.error='Ambiguous coincident routes';if(r.metrics.touchingElbowPairs)r.error='Two opposite turns form a false junction';if(r.metrics.mostRemoteCallout?.centerToAnchorPx>160.01)r.error='Detached automatic caption';}
 if(r.error){fs.writeFileSync(path.join(out,c.id+'.diagram'),c.source);console.log(JSON.stringify(r));}results.push(r);
}
fs.writeFileSync(path.join(out,'results.json'),JSON.stringify(results,null,2));console.log(`${results.length} distinct sources; ${results.filter(r=>r.error).length} failures.`);if(results.some(r=>r.error))process.exitCode=1;
