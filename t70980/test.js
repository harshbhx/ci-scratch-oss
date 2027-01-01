// Serves a dashboard.html on the server's own /dashboard URL (same origin, the other assets come from
// the official binary) and counts the visible balloons while hovering the charts.
const { chromium } = require('playwright');
const fs = require('fs');

const BASE = 'http://127.0.0.1:8123';
const series = (expr) => `SELECT toUInt32(1798761600 + number * 60) AS t, ${expr} AS v FROM numbers(30) ORDER BY t`;
const range = (from, count) => `SELECT toUInt32(1798761600 + (number + ${from}) * 60) AS t, number AS v FROM numbers(${count}) ORDER BY t`;
const queries = [
    { title: '00:00 - 00:29', query: series('number') },
    { title: '00:00 - 00:14, ends early', query: range(0, 15) },
    { title: '00:15 - 00:29, starts late', query: range(15, 15) },
];
// For each hovered position, which charts have data at that time.
const expected = { 0.3: ['shown', 'shown', '-'], 0.9: ['shown', '-', 'shown'] };
const state = { host: BASE, user: 'default', queries, params: { rounding: '60', seconds: '86400' }, search_query: '', customized: true };
const hash = Buffer.from(JSON.stringify(state)).toString('base64');

(async () => {
    const browser = await chromium.launch();
    const results = {};
    for (const variant of ['before', 'after']) {
        const page = await browser.newPage({ viewport: { width: 1400, height: 900 } });
        const errors = [];
        page.on('pageerror', (e) => errors.push(e.message));
        await page.route((url) => url.pathname === '/dashboard', (route) => route.fulfill({
            contentType: 'text/html; charset=UTF-8', body: fs.readFileSync(`${__dirname}/${variant}.html`, 'utf8') }));
        await page.goto(`${BASE}/dashboard#${hash}`);
        await page.waitForFunction(() => document.querySelectorAll('.u-over').length === 3, null, { timeout: 30000 });
        await page.waitForTimeout(1000);
        const visible = () => page.evaluate(() => [...document.querySelectorAll('.chart')].slice(0, 3).map((c) => {
            const l = c.querySelector('.u-legend');
            if (l.style.display === 'none') return '-';
            // The balloon has to start inside the plot area of its own chart, otherwise nobody sees it.
            const r = l.getBoundingClientRect();
            const o = c.querySelector('.u-over').getBoundingClientRect();
            const inside = r.top >= o.top - 1 && r.top <= o.bottom + 1 && r.left >= o.left - 1 && r.right <= o.right + 1;
            return (inside ? '' : 'OUTSIDE ') + l.innerText.replace(/\s+/g, ' ').trim();
        }));
        const steps = {};
        const b = await (await page.$('.u-over')).boundingBox();
        for (const at of Object.keys(expected)) {
            await page.mouse.move(b.x + b.width * at, b.y + b.height * 0.5, { steps: 5 });
            await page.waitForTimeout(300);
            steps[at] = await visible();
            await page.screenshot({ path: `${__dirname}/${variant}-range-${at}.png` });
        }
        await page.mouse.move(2, 2, { steps: 5 });
        await page.waitForTimeout(300);
        steps['mouse away'] = await visible();
        steps['page errors'] = errors;
        results[variant] = steps;
        await page.close();
    }
    await browser.close();
    console.log(JSON.stringify(results, null, 2));

    let failed = false;
    for (const [at, want] of Object.entries(expected)) {
        const got = results.after[at].map((x) => x === '-' ? '-' : x.startsWith('OUTSIDE') ? 'OUTSIDE' : 'shown');
        if (got.join() !== want.join()) { console.log(`FAIL at ${at}: got ${got}, want ${want}`); failed = true; }
    }
    if (results.after['mouse away'].some((x) => x !== '-') || results.after['page errors'].length) { console.log('FAIL: after, mouse away or errors'); failed = true; }
    process.exit(failed ? 1 : 0);
})();
