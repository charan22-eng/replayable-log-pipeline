import { createHistogram, monitorEventLoopDelay } from 'node:perf_hooks'

// Precompute invariant serialization. Each request owns its bytes until fetch resolves.
export function compilePayload({ raw, source: { pack } }) {
  if (pack === 'suricata' || pack === 'waf') {
    const template = JSON.stringify({ ...JSON.parse(raw), bench: '' })
    const start = template.lastIndexOf('"bench":""') + 9
    const prefix = template.slice(0, start)
    const suffix = template.slice(start)
    const width = Math.max(0, 1024 - Buffer.byteLength(template))
    return i => Buffer.from(prefix + (' seq=' + i + ' ').padEnd(width, 'x') + suffix)
  }
  if (pack === 'cef' || pack === 'fortigate') {
    const width = Math.max(12, 1017 - raw.length)
    return i => Buffer.from(raw + ' bench=' + String(i).padEnd(width, 'x'))
  }
  const width = Math.max(0, 1024 - Buffer.byteLength(raw))
  return i => Buffer.from(raw + (' seq=' + i + ' ').padEnd(width, 'x'))
}

// Slots are due at 0, 1/rate, ... strictly before the window closes.
export function due(elapsedMs, rate, offered) {
  return Math.min(offered, 1 + Math.floor(elapsedMs * rate / 1000))
}

function milliseconds(histogram, divisor) {
  const p = q => histogram.count ? +(histogram.percentile(q) / divisor).toFixed(3) : null
  return { samples: histogram.count, p50: p(50), p95: p(95), p99: p(99) }
}

export function telemetry() {
  const latency = createHistogram()
  const loop = monitorEventLoopDelay({ resolution: 10 })
  const cpu = process.cpuUsage()
  let peak = 0
  loop.enable()
  return {
    dispatched(size) { peak = Math.max(peak, size) },
    received(ms) { latency.record(Math.max(1, Math.round(ms * 1000))) },
    finish() {
      loop.disable()
      const { user, system } = process.cpuUsage(cpu)
      return { peakInFlight: peak, cpuMs: (user + system) / 1000,
        admissionMs: milliseconds(latency, 1000), eventLoopDelayMs: milliseconds(loop, 1e6) }
    }
  }
}
