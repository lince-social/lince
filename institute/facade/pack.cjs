const fs = require('node:fs')
const path = require('node:path')
const read = (file) => fs.readFileSync(path.join(__dirname, file), 'utf8')
const output = process.argv[2]
if (!output || path.resolve(output) === path.join(__dirname, 'index.html'))
  throw Error('Pass the destination HTML path outside the source folder')
const samples = {}
for (const file of fs.readdirSync(path.join(__dirname, 'samples')).sort()) {
  if (!file.endsWith('.js')) continue
  const [, key, body] = read('samples/' + file).match(
    /^window\.parkSample\('([a-z0-9-]+)','([A-Za-z0-9+/=]+)'\)\s*$/,
  )
  samples[key] = body
}
function inline(src) {
  return '<script>' + src.replaceAll(/<\/script/gi, '<\\/script') + '</script>'
}
const html = read('index.html')
  .replace(
    /<link rel="stylesheet" href="park\.css"\s*\/?>/,
    () => '<style>' + read('park.css') + '</style>',
  )
  .replace(/<script src="([^"]+)"><\/script>/g, (_, src) => inline(read(src)))
  .replace(
    '</head>',
    () =>
      inline('window.parkEmbedded=' + JSON.stringify(samples)) +
      '<script type="text/plain" id="licences">' +
      read('vendor/LICENCES.txt') +
      '\n' +
      read('SOURCES.md') +
      '</script></head>',
  )
if (html.includes('<script src=') || !html.includes('<style>'))
  throw Error('Missing embedded assets')
fs.writeFileSync(output, html)
console.log(output, Buffer.byteLength(html), 'bytes')
