import * as CFI from './vendor/epubcfi.js'

const BLOCKS = new Set('address article aside blockquote body dd div dl dt figcaption figure footer h1 h2 h3 h4 h5 h6 header hr li main nav ol p pre section table td th tr ul'.split(' '))
const HIDDEN = new Set(['script', 'style', 'head', 'svg', 'math', 'rt', 'rp'])
const spineStep = (index) => `/6/${(index + 1) * 2}`

/** Every word of a chapter with the DOM point it starts at. A word may span inline elements, such as a drop cap. */
export function wordsOf(doc) {
  const words = []
  let word = null
  const end = () => { if (word) words.push(word); word = null }
  const visit = (node) => {
    if (node.nodeType === 3 || node.nodeType === 4) {
      for (const { 0: text, index } of node.data.matchAll(/\s+|\S+/g)) {
        if (/^\s/.test(text)) end()
        else if (word) word.text += text
        else word = { text, node, offset: index }
      }
      return
    }
    if (node.nodeType !== 1) return
    const tag = node.localName.toLowerCase()
    if (HIDDEN.has(tag)) return
    const breaks = BLOCKS.has(tag) || tag === 'br'
    if (breaks) end()
    for (const child of node.childNodes) visit(child)
    if (breaks) end()
  }
  visit(doc.querySelector('body'))
  return words
}

/** The CFI BookOrbit stores for a word. */
export function cfiOf(doc, sectionIndex, { node, offset }) {
  const range = doc.createRange()
  range.setStart(node, offset)
  range.collapse(true)
  return CFI.joinIndir(spineStep(sectionIndex), CFI.fromRange(range))
}

export function sectionOf(cfi) {
  const parsed = CFI.parse(cfi)
  const [spine] = parsed.parent ?? parsed
  return spine.at(-1).index / 2 - 1
}

/** The word a stored CFI points at: the one holding the point, else the next one. */
export function wordIndexAt(doc, words, cfi) {
  const parsed = CFI.parse(cfi)
  ;(parsed.parent ?? parsed).shift()
  const point = CFI.toRange(doc, parsed)
  point.collapse(true)
  const at = doc.createRange()
  let low = 0, high = words.length
  while (low < high) {
    const middle = (low + high) >> 1
    at.setStart(words[middle].node, words[middle].offset)
    at.collapse(true)
    if (at.compareBoundaryPoints(Range.START_TO_START, point) <= 0) low = middle + 1
    else high = middle
  }
  const before = words[low - 1]
  const inside = before && before.node === point.startContainer && point.startOffset < before.offset + before.text.length
  return inside ? low - 1 : Math.min(low, words.length - 1)
}

/** Whole-book percentage, weighted by chapter file size like BookOrbit's reader. */
export function percentageOf(sizes, sectionIndex, fraction) {
  const sum = (list) => list.reduce((a, b) => a + b, 0)
  return (sum(sizes.slice(0, sectionIndex)) + sizes[sectionIndex] * fraction) / sum(sizes) * 100
}
