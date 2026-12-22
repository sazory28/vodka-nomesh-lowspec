import assert from 'node:assert/strict'
import test from 'node:test'
import { releaseNotes } from '../src/updateNotes.ts'

const body = [
  '## Español', '', '**Más FPS.**', '', '### Empezar a jugar', '1. Extrae el ZIP', '',
  '### Novedades', '- **Más FPS:** sin bajar la `calidad`.', '- Ver [la guía](https://example.invalid)', '',
  '| a | b |', '| :--- | ---: |', '### Actualizar encima', 'Borra algo', '---', '',
  '## English', '', '- **To start:** extract the ZIP', '> A quote', '<b>html</b>',
].join('\r\n')

test('update notes show only the news, in the closest language', () => {
  assert.deepEqual(releaseNotes(body, 'es'), [
    { kind: 'item', text: 'Más FPS: sin bajar la calidad.' },
    { kind: 'item', text: 'Ver la guía' },
  ])
  for (const language of ['en', 'ko']) {
    assert.deepEqual(releaseNotes(body, language), [
      { kind: 'item', text: 'To start: extract the ZIP' },
      { kind: 'text', text: 'A quote' },
    ])
  }
})

test('update notes without the expected headings are still shown, and stay short', () => {
  assert.deepEqual(releaseNotes('Fix\n# Title\nsnake_case_name *soft*', 'es'), [
    { kind: 'text', text: 'Fix' }, { kind: 'heading', text: 'Title' }, { kind: 'text', text: 'snake_case_name soft' },
  ])
  assert.deepEqual(releaseNotes('', 'es'), [])
  assert.equal(releaseNotes('- x\n'.repeat(500), 'en').length, 40)
})
