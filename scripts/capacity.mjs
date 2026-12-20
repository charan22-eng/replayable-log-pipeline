// Report the service objective independently of the stricter full-offer check.
import { readFile } from 'node:fs/promises'
import { pathToFileURL } from 'node:url'
import { audit, markdown } from './audit.mjs'

export function capacity(report) {
  if (report.durationSeconds !== 900 || report.warmupSeconds !== 30 ||
      report.workers !== 4 || report.hotSource !== false ||
      report.offeredRate !== 2050 || report.injector?.concurrency !== 1024) {
    throw Error('Unexpected capacity workload')
  }
  return audit(report, {minRate:2000, maxP95:5000})
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const report = JSON.parse(await readFile(process.argv[2], 'utf8'))
  const result = capacity(report)
  console.log('## Service objective at 2,050 scheduled events/s')
  console.log(markdown(report, result))
  if (!result.accepted) process.exitCode = 1
}
