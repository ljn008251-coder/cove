import assert from 'node:assert/strict'
import { localTitle } from './local-title.mjs'

const subject = localTitle(['请修复登录失败'])
assert.ok(subject.includes('登录失败'))
assert.equal(localTitle(['请修复登录失败','继续']), subject)
assert.match(localTitle(['请修复登录失败','换个话题，优化全文搜索']), /全文搜索/)
assert.equal(localTitle(['https://example.invalid']), '')
assert.equal(localTitle(['token=example']), '')
