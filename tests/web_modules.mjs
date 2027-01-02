// Runs the module tests. Each imported file registers its own.
import {tests} from './web_modules_support.mjs'
import './web_modules_connect.mjs'
import './web_modules_workbench.mjs'
import './web_modules_session.mjs'
import './web_modules_input.mjs'
import './web_modules_transfer.mjs'
import './web_modules_clipboard.mjs'

const EXPECTED_TESTS = 52

if (tests.length !== EXPECTED_TESTS) {
    throw new Error(
        `Found ${tests.length} module tests instead of ${EXPECTED_TESTS}: import every test file here and keep the count current`
    )
}
const failures = []
for (const {name, fn} of tests) {
    try {
        await fn()
    } catch (err) {
        failures.push(`[${name}] ${err.stack}`)
    }
}
if (failures.length) {
    throw new Error(`${failures.length} of ${tests.length} module tests failed\n${failures.join('\n')}`)
}
console.log(`Passed ${tests.length} module tests.`)
