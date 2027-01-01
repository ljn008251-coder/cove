// Offline Chinese title example. Pass user prompts only. Keep explicit titles intact.
import { fallbackSessionTitle, normalizeSessionTitle } from '@deepseek-ai/dsh-session-title'

const change = /^(?:接下来|现在|然后|再来|下面|另外|接着)?[，, ]*(?:换个(?:话题|问题|任务)|新(?:话题|问题|任务|需求)|改为|换成|转到|switch to|new (?:topic|task))[\s，,:：]*/iu
const filler = /^(?:请问|我想(?:要|知道)?|能不能|能否|麻烦(?:你)?|帮(?:我|忙)|能帮我|可以(?:帮我)?|请你?|你(?:能|帮我)|给我|能否帮忙|能不能帮忙|那就|先|再|继续|[，, ])+/u
const vague = /^(?:你好|您好|在吗|收到|好的?|好啊|谢谢.*|对的?|行|可以|没问题|开始|继续.*|接着|测试|确认|明白了|完成了吗|没错|为什么|怎么回事|怎么样|还有吗|就这样|用这个|这个|这个呢|再来|再试试|能实现吗|(?:这|那)(?:个|些)?(?:又)?(?:是)?(?:啥|什么|怎么回事)(?:意思|东西)?[呢呀啊吗]?|hi|hello|yes|no|ok(?:ay)?|go on|continue|thanks?)$/iu
const book = /^(?:接续|继续|续接|接手|接着|恢复)?\s*《([^》\n]{2,100})》/u
const action = /^(?:请|先|再)?(修复|修正|排查|检查|解决|优化|设计|开发|搭建|配置|安装|卸载|清理|整理|导出|导入|迁移|制作|生成|编写|测试|分析|调研|对比|比较|翻译|适配|改造|更新|升级|调整|重构|添加|实现|创建|删除|修改|完善|部署|接入|总结|撰写|整理一下)(?:一下|下)?\s*(.+)/u
const keywords = /自动(?:重)?命名|动态(?:更名|改名|编号|命名)|重命名|输入建议|自动补全|对话框建议|语音合成|语音识别|视频剪辑|视频配音|批量配音|字幕翻译|批量导出|数据迁移|记忆系统|模型选型|性能优化|备份恢复|文件管理|会话管理|侧栏搜索|全文搜索|权限管理|登录失败|启动失败|无法启动|连接失败|安装失败|自动更新|自动备份/gu

function clean(raw) {
  return normalizeSessionTitle(raw
    .replace(/^\s*>[^\n]*/gmu, ' ')
    .replace(/\x60{3}[\s\S]*?(?:\x60{3}|$)/gu, ' ')
    .replace(/<[^>\n]+>|\[(?:Attached (?:image|file)|Image #)[^\]]*\]/giu, ' ')
    .replace(/https?:\/\/\S+|[a-z]:[\\/]\S+|\b[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\b/giu, ' ')
    .replace(/^[#*\-\s]+|[!！?？。…，,\s]+$/gu, ''), 1800)
}

function candidate(raw) {
  const continuation = raw.trim().match(book)?.[1]
  if (continuation && raw.includes('【本次要求】')) {
    const request = raw.slice(raw.lastIndexOf('【本次要求】') + 6)
    const next = candidate(request)
    if (next?.score >= 4) return next
    return { text: clean(continuation), score: 3 }
  }
  let line = clean(raw)
  if (!line || vague.test(line) || line.startsWith('/') || /(?:password|secret|api[_ -]?key|token|密码|密钥)\s*[:=：]/iu.test(line)) return
  const shift = change.test(line)
  line = line.replace(change, '').replace(filler, '').replace(/^一下/u, '')
  if (!line || vague.test(line)) return
  const named = line.match(book)?.[1]
  const terms = [...new Set(line.match(keywords) || [])]
  const verb = line.match(action)
  let text, score
  if (named) {
    text = named
    score = 4
  } else if (terms.length >= 2) {
    text = terms.slice(0, 2).join('与')
    score = 6
  } else if (verb) {
    let obj = verb[2].split(/[，。！？,;；\n]/u)[0].replace(/(?:一下|的问题|吧|好吗)$/u, '').trim()
    if (/^(?:这|那)(?:个|些)?(?:问题|功能|方法|方案|东西)?$|^一下$/u.test(obj)) return
    if (terms.length && (obj.length > 16 || !obj.includes(terms[0]))) obj = terms[0]
    obj = obj.replace(/(?:的)?(?:废弃|没用|无用|冗余|多余|过期|不需要)的?(?:程序|文件|项目|缓存|数据)(?:、.*)?$/u, '残留')
      .replace(/(?:的)?(?:使用)?(?:方法|功能|操作|方式)$/u, '')
    if (obj.length > 15) obj = obj.split(/[、（(]|(?:以便|然后|并且|并将|要求是|需要|希望|让它)/u)[0].trim()
    if (!obj || obj.length < 2) return
    const op = (verb[1] === '删除' && obj.endsWith('残留')) ? '清理' : verb[1]
    text = obj.length <= 15 ? obj + op : op + obj
    score = 5
  } else if (terms.length) {
    text = terms[0]
    const product = line.match(/\b(?:Cove|Orca|Codex|DSH|Claude|ChatGPT|OpenCode|GitHub|Windows|Excel|Python)\b/iu)?.[0]
    if (product) text = product + ' ' + text
    score = 4
  } else {
    text = line.split(/[，。！？,;；?]/u).find(s => s.trim().length >= 4 && !vague.test(s.trim()))?.trim()
    if (!text) return
    text = text.replace(/^(?:怎么还有|如何|为什么|怎么|能否|能不能|有没有|请问|关于)/u,'')
      .replace(/(?:怎么做|怎么办|怎么用|怎么实现|如何实现|是否支持|可以吗|好吗|吗|呢|吧|啊)$/u, '')
      .replace(/(?:的相关|相关的)/u, ' ')
    if (vague.test(text) || text.length < 3 || /^(这个|那个|你刚才|我刚才|还有|那你|就按|能改掉|好像|可以了)/u.test(text)) return
    score = 2
  }
  text = text.replace(/\b(cove|orca|codex|dsh|github|claude|opencode|chatgpt)\b/giu, t =>
    ({ cove:'Cove', orca:'Orca', codex:'Codex', dsh:'DSH', github:'GitHub', claude:'Claude', opencode:'OpenCode', chatgpt:'ChatGPT' })[t.toLowerCase()])
  const short = fallbackSessionTitle(text, 7, 52).replace(/[，。：、；,:;的与和]+$/u, '')
  text = short + (short.length < text.length - 1 ? '…' : '')
  if (text.length >= 2 && !vague.test(text)) return { text, score, shift }
}

// A short follow-up cannot reword a specific title. A new task verb or an
// explicit topic switch can replace it, even when the previous title was longer.
export function localTitle(messages) {
  let best
  for (const prompt of messages) {
    const next = candidate(prompt)
    if (!next) continue
    if (!best || next.shift || next.score > best.score ||
        (next.score >= 4 && best.score >= 4 && !/^(?:继续|再|那|这个|能|可以吗|还有|怎么|现在是|为什么|如何|是否|对了)/u.test(clean(prompt)) && !best.text.includes(next.text) && !/[?？]$/u.test(prompt.trim())) ||
        (next.score === 5 && !/^(?:继续|再|接着)/u.test(prompt.trim()))) best = next
  }
  return best?.text || ''
}
