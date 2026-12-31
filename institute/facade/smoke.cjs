const { chromium } = require('playwright-core')
const path = require('node:path')
const { pathToFileURL } = require('node:url')
const assert = require('node:assert/strict')
async function test() {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM,
    headless: true,
    args: [
      '--use-gl=angle',
      '--use-angle=swiftshader',
      '--enable-unsafe-swiftshader',
      '--disable-dev-shm-usage',
    ],
  })
  try {
    const page = await browser.newPage({
      viewport: { width: 960, height: 660 },
    })
    const errors = []
    let simulateNetwork = false
    const remote = []
    page.on('pageerror', (e) => {
      errors.push(e.message)
      console.log(e)
    })
    page.on('request', (r) => {
      if (r.url().startsWith('http')) {
        if (!simulateNetwork)
          errors.push('Unexpected network request ' + r.url())
        else remote.push(r.url())
      }
    })
    const run = (s) => page.evaluate(s),
      key = (k) => page.keyboard.press(k),
      click = (s) =>
        page
          .locator('[data-do="' + s + '"]:visible')
          .first()
          .click(),
      wait = (s) => page.waitForFunction(s, null, { timeout: 30000 }),
      field = (s) => page.locator('[data-field="' + s + '"]')
    const shot = async (n) => {
      if (process.env.OUTPUT)
        await page.screenshot({
          path: path.join(process.env.OUTPUT, n + '.png'),
        })
    }
    await page.goto(
      pathToFileURL(process.argv[2] || path.join(__dirname, 'index.html')).href,
    )
    await wait(
      "Globe.ready && document.getElementById('mark1')?.hidden===false",
    )
    assert.equal(await run('state.active'), 'scale')
    await wait('Tiles.status().hit>0 && !Tiles.status().loading')
    await shot('start')
    console.log('Stonehenge ready')
    await key('e')
    await wait("state.active==='square'")
    await shot('grid')
    await page.keyboard.down('w')
    await wait("state.active==='scale'")
    await page.keyboard.up('w')
    await page.waitForTimeout(350)
    assert.equal(await run('state.active'), 'scale')
    console.log('Portal and reverse crossing')
    await click('edit')
    await click('newPortal')
    await field('dest.x').fill('12')
    await click('armPortal')
    await page.mouse.click(730, 508)
    await wait('state.portals.length===4')
    assert.equal(await run('state.portals[2].dest.x'), 12)
    console.log('Placed a pair')
    await page.locator('.gate').last().click()
    await wait("state.active==='square'")
    assert.equal(await run('state.square.x'), 12)
    await page.reload()
    await wait(
      "Globe.ready && state.active==='square' && state.portals.length===4",
    )
    await key('e')
    await wait("state.active==='scale'")
    await key('Home')
    console.log('Saved link and custom arrival')
    await click('layers')
    assert.deepEqual(await page.locator('.modes button').allTextContents(), [
      'Terrain',
      'City',
    ])
    await click('look:City')
    assert.equal(await run('state.style.view'), 'City')
    await click('look:Terrain')
    await key('Escape')
    await click('edit')
    await click('patch')
    await field('paint').selectOption('Dig')
    await click('armBrush')
    await page.mouse.click(525, 447)
    await wait('state.edits.length===1')
    assert.equal(await run('delta(state.edits[0])'), -1)
    const lower = await run('Globe.floor(state.edits[0])')
    const atStroke = await run('state.edits[0]')
    await key('Control+z')
    assert.equal(await run('state.edits.length'), 0)
    assert((await page.evaluate((p) => Globe.floor(p), atStroke)) - lower > 0.5)
    await key('Escape')
    await key('f')
    await page.keyboard.down('q')
    await page.waitForTimeout(450)
    await page.keyboard.up('q')
    assert.equal(await run('state.scale.clear'), 0)
    console.log('Surface edits, undo and ground clamp')
    await click('places')
    await click('go:Earth')
    await wait('state.scale.mode==="Orbit"')
    await shot('orbit')
    await click('places')
    await click('go:Matterhorn')
    await wait('Tiles.status().hit>=4 && !Tiles.status().loading')
    await page.waitForTimeout(1500)
    await shot('alpine')
    await click('places')
    await click('go:Porto Alegre')
    await wait(
      'Tiles.status().cityTiles>=6 && !Tiles.status().loading && Tiles.status().words.some(n=>n.startsWith("Rua "))',
    )
    assert.equal(await run('state.scale.lon/rad'), -51.17429)
    assert.equal(await run('state.style.view'), 'City')
    assert(await run('Tiles.status().count>40000'))
    assert(
      await run('Tiles.status().words.some(n=>n.includes("Protásio Alves"))'),
    )
    await shot('city')
    await key('l')
    await page.getByText('City detail', { exact: true }).click()
    await field('names').uncheck()
    await wait('!Tiles.status().words.some(n=>n.startsWith("Rua "))')
    await field('places').uncheck()
    await wait('Tiles.status().words.length===0')
    await field('footprints').uncheck()
    await shot('blocks')
    await field('footprints').check()
    await field('places').check()
    await field('names').check()
    await click('paint:Terrain')
    await page.mouse.move(398, 315)
    await page.mouse.down()
    await page.mouse.move(567, 359, { steps: 5 })
    await page.mouse.up()
    await wait('state.edits.length>1 && !cityAt(state.scale)')
    await page.waitForTimeout(800)
    await shot('cutout')
    await key('Control+z')
    assert(await run('state.edits.length===0 && cityAt(state.scale)'))
    await key('Escape')
    await key('l')
    await click('look:Terrain')
    await wait(
      'Tiles.status().cityTiles===0 && Tiles.status().words.length===0',
    )
    await click('paint:City')
    await page.mouse.click(480, 330)
    await wait('cityAt(state.scale) && Tiles.status().cityTiles>0')
    await key('Escape')
    await key('Control+z')
    await key('p')
    await wait("state.style.view==='City' && Tiles.status().words.length>10")
    await page.mouse.move(480, 330)
    await page.mouse.wheel(0, -230)
    await page.mouse.wheel(0, -210)
    await wait('state.scale.clear<620 && Tiles.status().detail>14')
    await page.waitForTimeout(1200)
    await shot('zoom')
    console.log('Street labels, detail, both brushes, drag and automatic zoom')
    await key('l')
    await click('look:Terrain')
    assert.equal(remote.length, 0)
    const file = require('node:fs').readFileSync(
      path.join(__dirname, 'samples', 'sat-6-21-37.js'),
      'utf8',
    )
    const body = Buffer.from(file.split("'")[3], 'base64')
    await page.route('https://tiles.versatiles.org/**', (route) => {
      const url = route.request().url()
      if (url.includes('/satellite-raster/12/'))
        return route.fulfill({
          headers: { 'Access-Control-Allow-Origin': '*' },
          contentType: 'image/webp',
          body,
        })
      return route.fulfill({
        status: 429,
        headers: { 'Access-Control-Allow-Origin': '*', 'Retry-After': '60' },
      })
    })
    await key('Escape')
    await click('places')
    await page.getByText('Go to coordinates').click()
    for (const [id, value] of [
      ['lat', '35.68'],
      ['lon', '139.76'],
      ['alt', '300'],
    ])
      await page.locator('#' + id).fill(value)
    await click('locate')
    await wait(
      'Math.abs(state.scale.lat/rad-35.68)<.0001 && Tiles.status().loading===0',
    )
    await key('l')
    await page.getByText('Map access', { exact: true }).click()
    simulateNetwork = true
    await field('live').check()
    await wait('Tiles.status().paused && Tiles.status().hit>0')
    assert(remote.length > 0 && remote.length < 10)
    assert(
      remote.every((url) =>
        /^https:\/\/tiles\.versatiles\.org\/tiles\/(satellite|elevation)-raster\/12\//.test(
          url,
        ),
      ),
    )
    await field('live').uncheck()
    await key('Escape')
    await key('Tab')
    await click('switch:square')
    await wait("state.active==='square' && !Tiles.status().loading")
    const paused = await run('JSON.stringify(state.scale)')
    await page.keyboard.down('d')
    await page.waitForTimeout(450)
    await page.keyboard.up('d')
    assert.equal(await run('JSON.stringify(state.scale)'), paused)
    console.log('Streaming, rate limit and inactive world')
    assert.deepEqual(errors, [])
  } finally {
    await browser.close()
  }
}
test().catch((e) => {
  console.error(e)
  process.exitCode = 1
})
