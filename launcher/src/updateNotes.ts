export type NoteBlock = { kind: 'heading' | 'item' | 'text'; text: string }

const MAX_BLOCKS = 40

/** The part of `body` under the first heading of `level` that matches, or null. */
function section(body: string, level: number, title: RegExp): string | null {
  const lines = body.split('\n')
  const mark = '#'.repeat(level) + ' '
  const start = lines.findIndex(line => line.startsWith(mark) && title.test(line))
  if (start < 0) return null
  const length = lines.slice(start + 1).findIndex(line => {
    const depth = /^(#+) /.exec(line)?.[1].length
    return depth !== undefined && depth <= level
  })
  return lines.slice(start + 1, length < 0 ? undefined : start + 1 + length).join('\n')
}

function plain(text: string): string {
  return text
    .replace(/!\[[^\]]*\]\([^)]*\)/g, '')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/\*\*|__|`/g, '')
    .replace(/(^|\s)[*_](\S(?:[^*_]*\S)?)[*_](?=\s|$|[.,;:])/g, '$1$2')
    .trim()
}

/**
 * Release notes for the update window. The releases carry a Spanish and an
 * English section, each with manual install steps that do not apply here, so
 * show only the "what's new" list in the closest language when there is one.
 */
export function releaseNotes(body: string, language: string): NoteBlock[] {
  const source = body.replace(/\r\n?/g, '\n')
  const spanish = section(source, 2, /español|spanish/i)
  const english = section(source, 2, /english|inglés/i)
  const localized = (language === 'es' ? spanish ?? english : english ?? spanish) ?? source
  const news = section(localized, 3, /novedades|what.?s new|new in/i) ?? localized
  const blocks: NoteBlock[] = []
  for (const line of news.split('\n')) {
    // Tables, rules and HTML have no useful plain form in a narrow window.
    if (/^\s*(\||<|-{3,}\s*$|\*{3,}\s*$)/.test(line)) continue
    const [, heading] = /^#+\s+(.*)$/.exec(line) ?? []
    const [, item] = /^\s*(?:[-*+]|\d+\.)\s+(.*)$/.exec(line) ?? []
    const text = plain(heading ?? item ?? line.replace(/^\s*>\s?/, ''))
    if (text) blocks.push({ kind: heading ? 'heading' : item ? 'item' : 'text', text })
    if (blocks.length === MAX_BLOCKS) break
  }
  return blocks
}
