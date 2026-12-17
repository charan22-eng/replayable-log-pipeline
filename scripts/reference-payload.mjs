// Frozen benchmark encoder from fe97c20 for byte parity and timing comparisons.
export function payload(sample, sequence) {
  const marker = ' seq=' + sequence + ' '
  const raw = sample.raw
  if (sample.source.pack === 'suricata' || sample.source.pack === 'waf') {
    const event = JSON.parse(raw)
    const base = JSON.stringify({...event, bench:marker})
    return Buffer.from(JSON.stringify({...event, bench:marker + 'x'.repeat(Math.max(0,1024-Buffer.byteLength(base)))}))
  }
  if (sample.source.pack === 'cef') return Buffer.from(raw + ' bench=' + String(sequence).padEnd(Math.max(12,1017-raw.length),'x'))
  if (sample.source.pack === 'fortigate') return Buffer.from(raw + ' bench=' + String(sequence).padEnd(Math.max(12,1017-raw.length),'x'))
  return Buffer.from(raw + marker + 'x'.repeat(Math.max(0,1024-Buffer.byteLength(raw+marker))))
}
