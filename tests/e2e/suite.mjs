import {phase, finish, setup, signIn} from './fixtures.mjs'
let failed = true
try {
  console.log('Running', phase)
  await signIn()
  if (phase === 'init') await setup()
  else await (await import('./scenarios.mjs')).run(phase)
  failed = false
} finally {
  await finish(failed)
}
console.log('Passed', phase)
