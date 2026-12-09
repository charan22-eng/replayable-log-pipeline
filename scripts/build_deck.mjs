import fs from 'node:fs/promises'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { Presentation, PresentationFile } from '@oai/artifact-tool'

const workspace = process.cwd()
const input = process.argv[2] || 'output/benchmark-qualification.json'
const benchmarks = JSON.parse(await fs.readFile(input, 'utf8'))
const build = path.join(workspace,'.local','pptx')
const output = path.resolve(process.argv[3] || 'output/technical-presentation.pptx')
const skill = process.env.ULPF_SLIDES_SKILL
const python = process.env.ULPF_ARTIFACT_PYTHON
if (!skill || !python) throw new Error('Set ULPF_SLIDES_SKILL and ULPF_ARTIFACT_PYTHON to the configured desktop runtime paths.')
const { finalizePresentation, makeSpeakerNotesParagraphs } = await import(pathToFileURL(path.join(skill,'container_tools','artifact_tool_utils.mjs')).href)
const deck = Presentation.create({slideSize:{width:1280,height:720}})
const font='Arial'
const ink='#142332', muted='#42596C', dark='#142332', teal='#087667', mint='#8EE1CD', white='#FFFFFF'
const edge='#D5E1E9', pale='#EDF5F6', wash='#F4F7FA'
const line={style:'solid',fill:'none',width:0}
const source='https://github.com/charan22-eng/replayable-log-pipeline'
const number=(value)=>new Intl.NumberFormat('en-US',{maximumFractionDigits:0}).format(value)

function text(slide,name,copy,x,y,w,h,options={}) {
  const shape=slide.shapes.add({name,geometry:'textbox',position:{left:x,top:y,width:w,height:h},fill:'none',line})
  shape.text=copy
  shape.text.style={typeface:font,fontSize:(options.size || 17)+'pt',bold:!!options.bold,
    color:options.color || ink,insets:0,wrap:'square',verticalAlignment:'top'}
  return shape
}
function box(slide,name,x,y,w,h,color) {
  return slide.shapes.add({name,geometry:'rect',position:{left:x,top:y,width:w,height:h},fill:color,line})
}
function body(title,subtitle) {
  const slide=deck.slides.add()
  slide.background.fill=white
  text(slide,'Title',title,66,52,1148,58,{size:34,bold:true})
  text(slide,'Subtitle',subtitle.replace(/\.$/,''),67,116,1140,60,{size:17,color:muted})
  return slide
}
function sub(slide,title,copy,x,y,w) {
  text(slide,'Panel heading',title,x,y,w,33,{size:20,bold:true})
  text(slide,title+' details',copy,x,y+42,w,123,{size:17,color:muted})
}
function note(slide,cues,sources) {
  slide.speakerNotes.text=makeSpeakerNotesParagraphs({cues,sources})
}
function footer(slide,copy) {
  box(slide,'Footer separator',66,658,1148,1,edge)
  text(slide,'Source footnote',copy,67,670,1144,23,{size:9.5,color:muted})
}
async function image(slide,file,alt,position) {
  const bytes=await fs.readFile(file)
  slide.images.add({blob:bytes.buffer.slice(bytes.byteOffset,bytes.byteOffset+bytes.byteLength),
    contentType:'image/png',alt,fit:'contain',position})
}

const cover=deck.slides.add()
cover.background.fill=dark
box(cover,'Accent',67,96,82,5,mint)
text(cover,'Problem number','SIH 2026   /   PROBLEM 26156',67,125,1120,39,{size:16,bold:true,color:mint})
text(cover,'Title','Replayable Log\nPipeline',64,219,1130,235,{size:68,bold:true,color:white})
text(cover,'Subtitle','Universal preprocessing for perimeter telemetry',68,473,1110,58,{size:25,color:'#B8D2E3'})
text(cover,'Evaluator','National Technical Research Organisation problem brief',68,614,1110,34,{size:15,color:'#B8D2E3'})
note(cover,['A firewall team needs one query language while retaining evidence from every source. Show the pipeline through that analyst workflow.'],['SIH 2026 Problem Statement 26156 provided in the brief.'])

const flow=body('The pipeline verifies raw bytes before parsing','Each result carries the capture ID and a reference to the original archive.')
const steps=[['Collect','Syslog, HTTP and files'],['Admit','Kafka offset receipt'],['Archive','SHA-256 and checkpoint'],['Normalize','Pinned OCSF 1.9.0 release'],['Deliver','OpenSearch and Parquet']]
steps.forEach(([title,desc],index)=>{
  const x=66+index*232
  box(flow,title+' stage',x,238,216,111,index===2 || index===3 ? pale : wash)
  text(flow,'Panel heading',title,x+14,252,184,30,{size:19,bold:true,color:index===2 || index===3 ? teal : ink})
  text(flow,title+' contract',desc,x+14,296,181,38,{size:13,color:muted})
  if(index<steps.length-1){
    box(flow,'Stage connector',x+216,295,16,2,teal)
  }
})
sub(flow,'Immutable capture identity','Stream UUID, partition, and offset give each capture its own ID. The archive makes the payload recoverable after a worker restart.',66,417,525)
sub(flow,'Idempotent delivery','PostgreSQL tracks search and lake progress independently. Retrying a batch uses the same capture IDs and projection release.',651,417,530)
footer(flow,'References  /  OCSF 1.9.0, IETF Syslog protocol and transport standards')
note(flow,['An HTTP acknowledgement marks Kafka admission. The verified archive checkpoint marks a later durability boundary.','Show how the immutable source bytes are independent of normalization.'],['https://github.com/ocsf/ocsf-schema/releases/tag/1.9.0','https://datatracker.ietf.org/doc/html/rfc5424','https://kafka.apache.org/44/configuration/topic-configs/'])

const replay=body('A parser change can recover historical records','Compare baseline and candidate releases on the same archived capture IDs.')
await image(replay,path.join(workspace,'output','screenshots','06-replay.png'),'Actual console showing baseline and candidate projections',{left:65,top:185,width:703,height:439})
sub(replay,'Review the source change','The synthetic WAF replaces client_ip with remote_ip. The candidate pack accepts both source fields.',804,198,372)
sub(replay,'Connect results to evidence','The comparison shows which events were recovered. Each record retains the capture ID and original SHA-256.',804,368,372)
footer(replay,'Evidence  /  Operator console replay using the repository’s synthetic WAF fixtures')
note(replay,['Open an example in the comparison. The legacy mapping reports a missing required field. The candidate carries the original endpoint value into OCSF.','Publication creates a named historical dataset. Live activation is a separate action.'],[source+'/tree/main/fixtures'])

const bench=body('Offline deployment and measured performance','Four pinned service images can run the console and data plane on one Linux AMD64 Docker host.')
const p95=benchmarks.latencyMs.p95
const cards=[
  [number(benchmarks.eventsPerSecond)+' /s','Broker admissions'],
  [p95 == null ? '—' : (p95/1000).toFixed(2)+' s','p95 search visibility'],
  [number(benchmarks.archiveDelta),'Captures archived'],
]
cards.forEach(([value,caption],index)=>{
  const x=66+index*390
  text(bench,caption+' value',value,x,210,365,100,{size:49,bold:true,color:index===0?teal:ink})
  text(bench,caption,caption,x+2,303,365,42,{size:17,color:muted})
})
box(bench,'Measurement separator',67,368,1145,1,edge)
sub(bench,'Single-host workload',benchmarks.durationSeconds+' seconds at '+number(benchmarks.offeredRate)+' offered events per second with '+benchmarks.workers+' workers. '+(benchmarks.reconciled?'Archive and search totals reconciled after drain.':'The report gives the variance after drain.'),67,410,529)
sub(bench,'Capacity model','The reference deployment targets 3 billion events per day. Size partitions, workers and storage from measured stage throughput, then validate on a cluster.',652,410,554)
footer(bench,'Evidence  /  Seeded benchmark JSON, i5-13420H Windows host with approximately 7.6 GiB Docker RAM')
note(bench,['The stage rates and latency probes are recorded in the release benchmark JSON. The 3 billion figure is an engineering sizing model.','Explain the signed image inventory and the pull-disabled startup.'],[source+'/releases/tag/v0.1.0'])

const onboarding=body('Onboard a source through its parser pack','Use a documented decoder, add typed field rules, and prove them against representative fixtures.')
sub(onboarding,'Register the source','Set the trusted sender identity, time zone and pack ID. Keep transport identity separate from a record’s claimed device.',67,196,568)
sub(onboarding,'Validate and compare','Test candidate mappings against public or synthetic samples. Use replay to inspect impact on a fixed archive selection.',67,363,568)
box(onboarding,'Repository panel',696,193,516,350,dark)
text(onboarding,'Panel heading','Evaluation release',721,219,449,44,{size:23,bold:true,color:white})
text(onboarding,'Repository address','github.com/charan22-eng/\nreplayable-log-pipeline',721,284,449,83,{size:19,bold:true,color:mint})
text(onboarding,'Contents','Source and setup instructions\nArchitecture document and demo video\nSigned air-gapped bundle and benchmark',721,394,449,122,{size:15,color:'#C9DCE7'})
footer(onboarding,'SIH 2026  /  Universal Log Pre-processing Framework  /  Problem 26156')
note(onboarding,['The tagged release combines the source repository, fixtures, deployment bundle, and evaluator files.','Ask the evaluator to review one event and rerun the WAF comparison.'],[source,source+'/releases/tag/v0.1.0'])

await fs.mkdir(build,{recursive:true})
await fs.mkdir(path.dirname(output),{recursive:true})
const candidate=path.join(build,'draft.pptx')
for(const [i,slide] of deck.slides.items.entries()){
  const preview=await deck.export({slide,format:'png',scale:1})
  await fs.writeFile(path.join(build,'slide-'+(i+1)+'.png'),new Uint8Array(await preview.arrayBuffer()))
}
await (await PresentationFile.exportPptx(deck)).save(candidate)
const result=await finalizePresentation({
  workspaceDir:workspace,candidatePath:candidate,finalPath:output,pythonExecutable:python,
  integrityValidatorPath:path.join(skill,'container_tools','inspect_presentation_package_integrity.py'),
  layoutValidatorPath:path.join(skill,'container_tools','inspect_presentation_layout_geometry.py'),
  layoutArgs:['--expected-slide-size-emu','12192000,6858000'],maxTotalSlideCount:5,explicitTotalSlideCount:5,
  fontPolicy:{basis:'design',families:[font]},verifyArtifactToolImport:true,
  receiptPath:path.join(build,'release.validation.json'),
})
console.log(JSON.stringify({output,slides:deck.slides.items.length,validated:!!result},null,2))
