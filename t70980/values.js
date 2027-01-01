// Serves a dashboard.html on the server's own /dashboard URL (same origin, the other assets come from
// the official binary) and counts the visible balloons while hovering the charts.
const { chromium } = require('playwright');
const fs = require('fs');

const BASE = 'http://127.0.0.1:8123';
const series = (expr) => `SELECT toUInt32(1798761600 + number * 60) AS t, ${expr} AS v FROM numbers(30) ORDER BY t`;
const queries = [
    { title: 'One', query: series('number') },
    { title: 'Two', query: series('30 - number') },
    { title: 'Large values', query: series('number * 1000000') },
    { title: 'Three (several series)', query: 'SELECT toUInt32(1798761600 + number * 60) AS t, number % 7 AS a, number % 11 AS b FROM numbers(30) ORDER BY t' },
];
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
        await page.waitForFunction(() => document.querySelectorAll('.u-over').length === 4, null, { timeout: 30000 });
        await page.waitForTimeout(1000);
        const visible = () => page.evaluate(() => [...document.querySelectorAll('.chart')].slice(0, 4).map((c) => {
            const l = c.querySelector('.u-legend');
            if (l.style.display === 'none') return '-';
            // The balloon has to start inside the plot area of its own chart, otherwise nobody sees it.
            const r = l.getBoundingClientRect();
            const o = c.querySelector('.u-over').getBoundingClientRect();
            const inside = r.top >= o.top - 1 && r.top <= o.bottom + 1 && r.left >= o.left - 1 && r.right <= o.right + 1;
            return (inside ? '' : 'OUTSIDE ') + l.innerText.replace(/\s+/g, ' ').trim();
        }));
        const steps = {};
        const overs = await page.$$('.u-over');
        for (let i = 0; i < 4; ++i) {
            const b = await overs[i].boundingBox();
            await page.mouse.move(b.x + b.width * 0.3, b.y + b.height * 0.5, { steps: 5 });
            await page.waitForTimeout(300);
            steps[`hover chart ${i + 1}`] = await visible();
            await page.screenshot({ path: `${__dirname}/${variant}-hover-${i + 1}.png` });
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

    const count = (v) => v.filter((x) => x !== '-' && !x.startsWith('OUTSIDE')).length;
    let failed = false;
    for (let i = 1; i <= 4; ++i) {
        if (count(results.before[`hover chart ${i}`]) !== 1) { console.log(`unexpected: before, chart ${i}`); failed = true; }
        if (count(results.after[`hover chart ${i}`]) !== 4) { console.log(`FAIL: after, chart ${i}`); failed = true; }
    }
    if (count(results.after['mouse away']) !== 0 || results.after['page errors'].length) { console.log('FAIL: after, mouse away or errors'); failed = true; }
    process.exit(failed ? 1 : 0);
})();
