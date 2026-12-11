import fs from 'node:fs/promises'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { Presentation, PresentationFile } from '@oai/artifact-tool'

const workspace = process.cwd()
const output = path.resolve(process.argv[3] || 'output/technical-presentation.pptx')
const screenshots = path.resolve(process.argv[4] || 'output/screenshots')
const benchmark = JSON.parse(await fs.readFile(process.argv[2] || 'output/benchmark-15min.json', 'utf8'))
const proof = JSON.parse(await fs.readFile(path.join(screenshots, 'capture.json'), 'utf8'))
const build = path.join(workspace, '.local', 'pptx-020')
const skill = process.env.ULPF_SLIDES_SKILL
const python = process.env.ULPF_ARTIFACT_PYTHON
if (!skill || !python) throw new Error('Set ULPF_SLIDES_SKILL and ULPF_ARTIFACT_PYTHON to the desktop runtime paths.')
const { finalizePresentation, makeSpeakerNotesParagraphs } = await import(pathToFileURL(path.join(skill, 'container_tools', 'artifact_tool_utils.mjs')).href)
const deck = Presentation.create({ slideSize: { width: 1280, height: 720 } })
const font = 'Georgia'
const ink = '#222e31', muted = '#546262', navy = '#20363c', sage = '#31594c', ivory = '#f7f5ef'
const copper = '#9a5631', border = '#cecfc3', darkMuted = '#dce8df'
const line = { style: 'solid', fill: 'none', width: 0 }
const github = 'https://github.com/charan22-eng/replayable-log-pipeline'
const release = github + '/releases/tag/v0.2.0'
const number = value => new Intl.NumberFormat('en-US', { maximumFractionDigits: 0 }).format(value)

function text(slide, name, copy, x, y, w, h, options = {}) {
  const shape = slide.shapes.add({ name, geometry: 'textbox',
    position: { left: x, top: y, width: w, height: h }, fill: 'none', line })
  shape.text = copy
  shape.text.style = { typeface: font, fontSize: (options.size || 17) + 'pt', bold: !!options.bold,
    color: options.color || ink, insets: 0, wrap: 'square', verticalAlignment: 'top' }
}

function rect(slide, name, x, y, w, h, fill) {
  slide.shapes.add({ name, geometry: 'rect', position: { left: x, top: y, width: w, height: h }, fill, line })
}

function body(title, subtitle, number) {
  const slide = deck.slides.add()
  slide.background.fill = ivory
  rect(slide, 'Masthead', 0, 0, 1280, 47, navy)
  text(slide, 'Project', 'Log Pipeline', 64, 11, 400, 24, { size: 15, color: ivory })
  text(slide, 'Title', title, 64, 82, 1160, 65, { size: 34 })
  text(slide, 'Subtitle', subtitle.replace(/\.$/, ''), 65, 149, 1140, 50, { size: 17, color: muted })
  rect(slide, 'Footer divider', 64, 662, 1152, 1, border)
  text(slide, 'Edition', 'SIH 2026 PS 26156     /     Evaluation release v0.2.0', 65, 675, 990, 25, { size: 10.5, color: muted })
  text(slide, 'Page number', String(number), 1190, 674, 28, 26, { size: 11, color: muted })
  return slide
}

function section(slide, heading, copy, x, y, width) {
  text(slide, 'Panel heading', heading, x, y, width, 34, { size: 19, bold: true })
  text(slide, heading + ' detail', copy, x, y + 40, width, 107, { size: 16.5, color: muted })
}

async function picture(slide, file, alt, left, top, width, height) {
  const bytes = await fs.readFile(path.join(screenshots, file))
  slide.images.add({ blob: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
    contentType: 'image/png', alt, fit: 'contain', position: { left, top, width, height } })
}

function note(slide, cues, sources) {
  slide.speakerNotes.text = makeSpeakerNotesParagraphs({ cues, sources })
}

const cover = deck.slides.add()
cover.background.fill = ivory
rect(cover, 'Right panel', 640, 0, 640, 720, navy)
rect(cover, 'Cover accent', 64, 141, 95, 3, copper)
text(cover, 'Problem', 'SIH 2026   /   PROBLEM 26156', 65, 71, 540, 31, { size: 15, color: sage })
text(cover, 'Title', 'Replayable Log\nPipeline', 61, 205, 560, 190, { size: 51 })
text(cover, 'Subtitle', 'Universal preprocessing for perimeter telemetry', 66, 417, 509, 83, { size: 21, color: muted })
text(cover, 'Release', 'Evaluation release v0.2.0', 66, 627, 540, 34, { size: 15, color: sage })
await picture(cover, 'cover-detail.png', 'Interactive Cisco ASA mapping sample from the sign-in screen', 663, 168, 590, 284)
text(cover, 'Sample caption', 'The sign-in sample shows how one firewall message maps to common fields.', 686, 488, 532, 76, { size: 17, color: darkMuted })
note(cover, ['Introduce the need to search across devices while keeping their original evidence. The sign-in example uses a synthetic firewall message.'], [release])

const flow = body('Archive original bytes before parsing', 'The same capture ID connects the original message to every searchable projection.', 2)
const steps = [
  ['Receive', 'Syslog, HTTP and file imports'],
  ['Queue', 'Kafka assigns a capture position'],
  ['Archive', 'Exact bytes and a verified checksum'],
  ['Normalize', 'Versioned parser packs and OCSF 1.9.0'],
  ['Deliver', 'OpenSearch and Parquet'],
]
for (const [index, [title, copy]] of steps.entries()) {
  const x = 64 + index * 234
  rect(flow, title + ' rule', x, 236, 211, 2, index === 2 ? copper : border)
  text(flow, 'Panel heading', title, x, 249, 211, 39, { size: 22, color: index === 2 ? sage : ink })
  text(flow, title + ' details', copy, x, 300, 207, 72, { size: 15, color: muted })
}
section(flow, 'A connected host can sample RIPE', 'The bridge forwards BGP updates from one collector into the local HTTP ingest API.', 64, 431, 510)
section(flow, 'Workers can resume delivery', 'PostgreSQL tracks archive checkpoints and independent progress for each output.', 652, 431, 524)
note(flow, ['The live RIPE connector runs outside the containers. The archive stores the received JSON payload and its SHA-256. Air-gapped evaluation uses the bundled fixtures.'], ['https://ris-live.ripe.net/manual/', 'https://github.com/ocsf/ocsf-schema/releases/tag/1.9.0'])

const routing = body('Investigate a live routing update', 'The evidence drawer puts RIPE routing details beside field lineage and archived bytes.', 3)
await picture(routing, 'routing-detail.png', 'Actual routing detail drawer from the live demonstration', 65, 207, 675, 421)
section(routing, 'Follow the source', 'The source register links directly to RIPE. Follow live refreshes the newest events every four seconds.', 775, 224, 418)
section(routing, 'Trace the peer IP', 'The parser maps the peer to the OCSF source endpoint. The archive supplies the AS path and prefixes.', 775, 389, 418)
note(routing, ['Point to a route announcement or withdrawal. The details come from the archived RIPE event. Field lineage exposes the input path and mapped target.'], ['https://ris-live.ripe.net/manual/', release])

const replay = body('Replay recovered ' + proof.recovered + ' archived RIPE updates', 'The baseline and candidate run against the same capture IDs and original checksums.', 4)
await picture(replay, 'replay-detail.png', 'Actual baseline and candidate comparison with the recovered count', 64, 211, 741, 355)
section(replay, 'Inspect what changed', 'The older release quarantined the updates. The restored RIPE pack normalized the same records.', 831, 233, 369)
section(replay, 'Publish a reviewed dataset', 'The demo exported ' + proof.exported + ' recovered events as OCSF NDJSON. The same dataset also has a Parquet manifest.', 831, 413, 369)
note(replay, ['Open the archived comparison for ripe-demo-review. Show the original SHA-256 above both projections. Then select the published dataset in Datasets.'], [release])

const bench = body('Run the demo offline or connect RIPE', 'The signed Linux AMD64 bundle contains the redesigned console and fixture-based evaluation path.', 5)
const metrics = [
  [number(benchmark.eventsPerSecond) + ' /s', 'Broker admissions'],
  [(benchmark.latencyMs.p95 / 1000).toFixed(2) + ' s', 'p95 search visibility'],
  [number(benchmark.archiveDelta), 'Captures reconciled'],
]
for (const [index, [value, caption]] of metrics.entries()) {
  const x = 65 + index * 390
  rect(bench, caption + ' rule', x, 221, 346, 2, border)
  text(bench, caption + ' value', value, x, 239, 373, 77, { size: 38, color: sage })
  text(bench, caption, caption, x, 317, 373, 37, { size: 15, color: muted })
}
section(bench, 'Recorded v0.1.0 benchmark', 'Fifteen minutes on one host with four workers at 2,000 offered events per second. The published report includes the measured target gaps.', 65, 394, 545)
section(bench, 'Evaluation files', 'The v0.2.0 release includes the source, narrated demo, screenshots, and the signed deployment bundle.', 665, 394, 520)
text(bench, 'Release address', 'github.com/charan22-eng/replayable-log-pipeline/releases/tag/v0.2.0', 66, 592, 1140, 31, { size: 14, color: sage })
note(bench, ['The throughput figures are the published v0.1.0 synthetic benchmark. The v0.2.0 walkthrough uses sampled live BGP for investigation and replay.'], [github + '/releases/download/v0.1.0/benchmark-15min.json', release])

await fs.mkdir(build, { recursive: true })
await fs.mkdir(path.dirname(output), { recursive: true })
for (const [index, slide] of deck.slides.items.entries()) {
  const preview = await deck.export({ slide, format: 'png', scale: 1 })
  await fs.writeFile(path.join(build, 'slide-' + (index + 1) + '.png'), new Uint8Array(await preview.arrayBuffer()))
}
const draft = path.join(build, 'draft.pptx')
await (await PresentationFile.exportPptx(deck)).save(draft)
await finalizePresentation({
  workspaceDir: workspace, candidatePath: draft, finalPath: output, pythonExecutable: python,
  integrityValidatorPath: path.join(skill, 'container_tools', 'inspect_presentation_package_integrity.py'),
  layoutValidatorPath: path.join(skill, 'container_tools', 'inspect_presentation_layout_geometry.py'),
  layoutArgs: ['--expected-slide-size-emu', '12192000,6858000'],
  maxTotalSlideCount: 5, explicitTotalSlideCount: 5,
  fontPolicy: { basis: 'design', families: [font] }, verifyArtifactToolImport: true,
  receiptPath: path.join(build, 'release.validation.json'),
})
console.log(JSON.stringify({ output, slides: deck.slides.items.length }))
