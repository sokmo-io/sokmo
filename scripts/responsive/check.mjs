/*
 * Opens every page of a local demo panel at phone, tablet, desktop and zoomed sizes and reports
 * layout problems. It fails when a page scrolls sideways or a box runs past the edge.
 *
 *   node scripts/responsive/check.mjs http://localhost:8020 [--page sites] [--view 320] [--json out.json] [--shots folder] [--theme light] [--fleet]
 *
 * With --look it checks instead that all pages look the same: titles, margins, tiles, icons, marks and buttons at
 * 1440 and 390 px. It fails when a page leaves the rule (rule.mjs). It takes three states of each kind of page, --all
 * takes every state. --dialogs also opens what each page can open. --usual lists every value and who has it.
 *
 * It needs agent-browser on the PATH and a throwaway panel with the demo data (see docs/responsive.md).
 * It opens menus and dialogs and never confirms one.
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { parseArgs } from 'node:util';

import { compareLooks, component } from './look.mjs';
import { measure } from './measure.mjs';
import { fleetPages, pages, views } from './pages.mjs';
import { broken } from './rule.mjs';
import { closeAll, lookAt, lookWidths, markOpeners, openWith, pagesToCheck, setView, SHARED } from './visit.mjs';

const { values: options, positionals } = parseArgs({
    allowPositionals: true,
    options: {
        page: { type: 'string' },
        view: { type: 'string' },
        json: { type: 'string' },
        shots: { type: 'string' },
        browsers: { type: 'string', default: '2' },
        theme: { type: 'string' },
        fleet: { type: 'boolean', default: false },
        look: { type: 'boolean', default: false },
        usual: { type: 'boolean', default: false },
        dialogs: { type: 'boolean', default: false },
        all: { type: 'boolean', default: false },
    },
});
if (!positionals[0]) {
    console.error('Give the address of a throwaway panel, such as http://localhost:8020.');
    process.exit(2);
}
const base = new URL(positionals[0]).origin;
if (!/^(localhost|127\.0\.0\.1|\[::1\])$/.test(new URL(base).hostname)) {
    console.error('Only for a panel on this machine: the check opens every page and dialog.');
    process.exit(2);
}

/** What fails the run. The other kinds are listed, to look at. */
const FAILS = [
    'sideways',
    'past-edge',
    'outside',
    'collide',
    'squeezed',
    'uneven',
    'odd-height',
    'square',
    'cut-tails',
    'title-gone',
    'below-fold',
    'broken',
];

const cookies = new Map();
async function request(path, init = {}) {
    const response = await fetch(base + path, {
        redirect: 'manual',
        ...init,
        headers: { ...init.headers, cookie: [...cookies].map(([key, value]) => `${key}=${value}`).join('; ') },
    });
    for (const line of response.headers.getSetCookie()) {
        const [, key, value] = /^([^=]+)=([^;]*)/.exec(line);
        cookies.set(key, value);
    }
    return response;
}
async function pageProps(path) {
    const html = await (await request(path)).text();
    const json = /<script data-page="app" type="application\/json">(.*?)<\/script>/s.exec(html)?.[1];
    if (!json) throw new Error(`${path} is not a page of the panel.`);
    return JSON.parse(json).props;
}

/** Signs in without the browser, so its password warnings stay out of the way, and finds the demo rows. */
async function signIn() {
    await request('/login');
    const answer = await request('/login', {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'x-xsrf-token': decodeURIComponent(cookies.get('XSRF-TOKEN')) },
        body: JSON.stringify({
            email: process.env.SOKMO_CHECK_EMAIL ?? 'asyraf@example.com',
            password: process.env.SOKMO_CHECK_PASSWORD ?? 'password',
        }),
    });
    if (answer.status >= 400) throw new Error(`Could not sign in: ${answer.status}`);
    if (options.fleet) return openFleet();
    const { sites, projects } = await pageProps('/sites');
    const { servers } = await pageProps('/servers');
    const site = (name) => sites.find((row) => row.name === name)?.id;
    const server = (test) => servers.find(test)?.id;
    const longSite = site('customer-support-portal-staging');
    if (!longSite) throw new Error('Load scripts/responsive/long-values.sql into the demo database first.');
    const deploysOf = async (id) => (await pageProps(`/deployments?site=${id}`)).deployments;
    const shop = site('shop');
    return {
        longSite,
        shop,
        longServer: server((row) => row.name.startsWith('acme-logistics')),
        longProject: projects.find((row) => row.name.startsWith('Acme Logistics')).id,
        server: server((row) => row.name === 'sg-prod-1'),
        provisioning: server((row) => row.status === 'provisioning'),
        failed: server((row) => row.status === 'failed'),
        longDeploy: (await deploysOf(longSite))[0].id,
        deploy: (await deploysOf(shop)).find((row) => row.status === 'rolled_back').id,
        liveDeploy: (await deploysOf(shop)).find((row) => row.status === 'succeeded').id,
    };
}

/** The large team of `db:seed fleet`, with its busiest server and largest project. */
async function openFleet() {
    const team = (await pageProps('/')).teams?.find((row) => row.name === 'Acme');
    if (!team) throw new Error('Add the large team first: cargo run -- db:seed fleet');
    await request(`/teams/${team.id}/switch`, {
        method: 'POST',
        headers: { 'x-xsrf-token': decodeURIComponent(cookies.get('XSRF-TOKEN')) },
    });
    const { sites, projects } = await pageProps('/sites');
    const busiest = (key) => {
        const counts = Map.groupBy(sites, (row) => row[key]);
        return [...counts].sort((a, b) => b[1].length - a[1].length)[0][0];
    };
    return { server: busiest('server_id'), project: busiest('project_id') ?? projects[0].id, site: sites[0].id };
}

const wait = (ms) => new Promise((done) => setTimeout(done, ms));

/** One browser, driven straight over its debugging address: a command-line call per step would be too slow. */
async function browser(session) {
    const cli = (...args) =>
        execFileSync('agent-browser', ['--session', session, ...args], { encoding: 'utf8', stdio: 'pipe' });
    cli('open', 'about:blank');
    const socket = new WebSocket(cli('get', 'cdp-url').trim());
    await new Promise((done, fail) => {
        socket.onopen = done;
        socket.onerror = () => fail(new Error('Could not reach the browser.'));
    });
    let last = 0;
    let target;
    const waiting = new Map();
    const listeners = new Map();
    socket.onmessage = ({ data }) => {
        const message = JSON.parse(data);
        if (message.id) {
            const call = waiting.get(message.id);
            waiting.delete(message.id);
            if (message.error) call?.fail(new Error(message.error.message));
            else call?.done(message.result);
        } else if (message.sessionId === target) listeners.get(message.method)?.(message.params);
    };
    // Without these a browser that dies or hangs ends the check with no result, or never.
    const giveUp = (reason) => {
        for (const { fail } of waiting.values()) fail(new Error(reason));
        waiting.clear();
    };
    socket.onclose = () => giveUp('The browser closed in the middle of the check. Run it again.');
    const send = (method, params = {}) =>
        new Promise((done, fail) => {
            const id = ++last;
            const late = setTimeout(() => giveUp(`The browser did not answer ${method} for a minute.`), 60_000);
            const settle = (then) => (value) => {
                clearTimeout(late);
                then(value);
            };
            waiting.set(id, { done: settle(done), fail: settle(fail) });
            if (socket.readyState !== WebSocket.OPEN) return giveUp('The browser is gone.');
            socket.send(JSON.stringify({ id, method, params, sessionId: target }));
        });
    const { targetInfos } = await send('Target.getTargets');
    const tab = targetInfos.find((info) => info.type === 'page');
    target = (await send('Target.attachToTarget', { targetId: tab.targetId, flatten: true })).sessionId;
    await Promise.all(['Page.enable', 'Runtime.enable', 'Network.enable'].map((method) => send(method)));
    await send('Emulation.setScrollbarsHidden', { hidden: true });
    await send('Emulation.setFocusEmulationEnabled', { enabled: true });
    if (options.theme)
        await send('Page.addScriptToEvaluateOnNewDocument', {
            source: `try { localStorage.setItem('sokmo:theme', ${JSON.stringify(options.theme)}) } catch {}`,
        });
    await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });

    const evaluate = async (expression) => {
        const { result, exceptionDetails } = await send('Runtime.evaluate', {
            expression,
            returnByValue: true,
            awaitPromise: true,
        });
        if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
        return result.value;
    };
    return {
        send,
        evaluate,
        on: (method, listener) => listeners.set(method, listener),
        close() {
            socket.close();
            // Everything is measured by now: a browser that does not answer takes no result away.
            try {
                cli('close');
            } catch (error) {
                console.error(`The browser ${session} did not close: ${error.message.split('\n')[0]}`);
            }
        },
    };
}

function merge(into, from) {
    for (const [key, value] of Object.entries(from)) {
        const nested = value && typeof value === 'object' && !Array.isArray(value) && into[key];
        into[key] = nested && !Array.isArray(into[key]) ? merge(into[key], value) : value;
    }
    return into;
}

/** Changes the page data in the HTML answer, for pages that ask for it. */
function rewrite(html, page) {
    return html.replace(
        /(<script data-page="app" type="application\/json">)(.*?)(<\/script>)/s,
        (_, open, json, end) => {
            const data = JSON.parse(json);
            if (page.component) data.component = page.component;
            if (page.flash) data.flash = page.flash;
            merge(data.props, page.props ?? {});
            return open + JSON.stringify(data).replaceAll('<', '\\u003c') + end;
        },
    );
}

/** The same for a page that asks again for a part of its data, as a tab does when it opens. */
function rewritePart(json, page) {
    const data = JSON.parse(json);
    const asked = Object.entries(page.props ?? {}).filter(([key]) => key in (data.props ?? {}));
    merge(data.props ?? {}, structuredClone(Object.fromEntries(asked)));
    return JSON.stringify(data);
}

/** Runs in the page: fields that a person has to scroll to, or that something lies on. */
function belowFold(labels) {
    return labels.flatMap((text) => {
        const label = [...document.querySelectorAll('main label')].find((one) => one.innerText.trim() === text);
        const field = label && document.getElementById(label.htmlFor);
        if (!field) return [{ kind: 'below-fold', el: text, detail: 'the field is not there' }];
        const { left, width, bottom } = field.getBoundingClientRect();
        const top = document.elementFromPoint(left + width / 2, bottom - 2);
        return field.contains(top)
            ? []
            : [{ kind: 'below-fold', el: text, detail: `ends at ${Math.round(bottom)} px` }];
    });
}

/** What --look read, of all pages. */
const looks = [];

async function checkPage(tab, page, view, found) {
    const size = view;
    const add = (state, problems) =>
        problems.forEach((problem) => found.push({ page: page.name, state, view: view.name, ...problem }));
    const measured = () =>
        tab.evaluate(`(${String(measure)})(${JSON.stringify({ touch: Boolean(view.touch), width: view.width })})`);
    const picture = async (state, view = size) => {
        if (!options.shots) return;
        const height = state ? 0 : await tab.evaluate('document.documentElement.scrollHeight');
        const whole = height > view.height && {
            captureBeyondViewport: true,
            clip: { x: 0, y: 0, width: view.width, height, scale: 1 },
        };
        // Rows of a long log below the screen are not drawn otherwise.
        if (whole)
            await tab.evaluate(
                "document.head.insertAdjacentHTML('beforeend', '<style>*{content-visibility:visible!important}</style>')",
            );
        // Chrome now and then refuses a tall picture. The screen itself will do; the check goes on without one.
        const { data } = await tab
            .send('Page.captureScreenshot', whole || {})
            .catch(() => tab.send('Page.captureScreenshot', {}))
            .catch(() => ({}));
        if (!data) return console.error(`No picture of ${page.name} at ${view.name}.`);
        const file = [page.name, state, view.name]
            .filter(Boolean)
            .join('-')
            .replace(/[^\w-]+/g, '_');
        writeFileSync(join(options.shots, `${file}.png`), Buffer.from(data, 'base64'));
    };

    const changed = page.component || page.props || page.flash || page.answers;
    tab.page = changed ? page : null;
    const asked = Object.keys(page.answers ?? {}).map((part) => ({ urlPattern: `*${part}*`, requestStage: 'Request' }));
    await tab.send(changed ? 'Fetch.enable' : 'Fetch.disable', {
        ...(changed && {
            patterns: [
                ...['Document', 'XHR', 'Fetch'].map((resourceType) => ({ resourceType, requestStage: 'Response' })),
                ...asked,
            ],
        }),
    });
    const errors = [];
    tab.on('Runtime.exceptionThrown', ({ exceptionDetails: { exception, text } }) =>
        errors.push((exception?.description ?? text).split('\n')[0]),
    );
    // The last page can poll. Without its cookies it would get those of a guest, and this page the sign-in.
    const left = new Promise((done) => tab.on('Page.loadEventFired', done));
    await tab.send('Page.navigate', { url: 'about:blank' });
    await Promise.race([left, wait(1000)]);
    await tab.send('Network.clearBrowserCookies');
    if (!page.guest)
        for (const [name, value] of cookies) await tab.send('Network.setCookie', { name, value, url: base });
    const loaded = new Promise((done) => tab.on('Page.loadEventFired', done));
    await tab.send('Page.navigate', { url: base + page.path });
    await Promise.race([loaded, wait(15000)]);
    const ready = await tab.evaluate(`(async () => {
        for (let i = 0; i < 100 && !document.querySelector('main h1, main h2'); i++) await new Promise((r) => setTimeout(r, 50));
        await document.fonts.ready;
        await new Promise((r) => setTimeout(r, ${options.look ? 150 : 350}));
        return Boolean(document.querySelector('main h1, main h2'));
    })()`);
    if (!ready) return add('', [{ kind: 'broken', el: page.path, detail: errors[0] ?? 'the page did not draw' }]);
    for (const text of page.press ?? [])
        await tab.evaluate(`(async () => {
            const all = ['main button', 'main summary', 'dialog[open] :is(button, summary, label)', 'main label', '[role=option]']
                .flatMap((where) => [...document.querySelectorAll(where)]);
            const has = (words) => words?.includes(${JSON.stringify(text)});
            (all.find((button) => has(button.textContent)) ?? all.find((button) => has(button.ariaLabel)))?.click();
            await new Promise((r) => setTimeout(r, 800));
        })()`);
    if (page.send)
        await tab.evaluate(`(async () => {
            const field = document.querySelector('dialog[open] input:not([type=radio])');
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field, ${JSON.stringify(page.send)});
            field.dispatchEvent(new Event('input', { bubbles: true }));
            await new Promise((r) => setTimeout(r, 50));
            field.form.requestSubmit();
            await new Promise((r) => setTimeout(r, 800));
        })()`);
    // An error takes the whole page away, and an empty page has nothing out of place.
    if (errors.length) return add('', [{ kind: 'broken', el: page.path, detail: errors[0] }]);
    if (lookViews) {
        const { looks: facts, problems } = await lookAt(tab, page, {
            views: lookViews,
            dialogs: options.dialogs,
            errors,
            picture,
        });
        for (const fact of facts) looks.push(fact);
        for (const problem of problems) found.push({ kind: 'broken', el: page.path, ...problem });
        return;
    }
    if (page.seen && view.height >= 800)
        add('', await tab.evaluate(`(${String(belowFold)})(${JSON.stringify(page.seen)})`));
    await picture('');
    add('', await measured());

    // A dialog that `press` opened covers the rest of the page.
    if (await tab.evaluate(`Boolean(document.querySelector('dialog[open]'))`)) return;
    const openers = await tab.evaluate(`(${String(markOpeners)})(${JSON.stringify(page.open ?? [])})`);
    for (const { mark, label } of openers) {
        // What every page has (search, account, the More sheet) is opened once, on the overview.
        if (SHARED.test(label) && page.name !== 'overview') continue;
        const opened = await openWith(tab, mark);
        if (errors.length) return add(label, [{ kind: 'broken', el: page.path, detail: errors[0] }]);
        if (!opened) continue;
        await picture(label);
        add(label, await measured());
        await closeAll(tab);
    }
}

const started = Date.now();
const chosen = options.view?.split(',') ?? views.map((view) => view.name);
const unknown = chosen.filter((name) => !views.some((view) => view.name === name));
if (unknown.length) {
    console.error(`No size ${unknown.join(', ')}. Choose from: ${views.map((view) => view.name).join(', ')}`);
    process.exit(2);
}
const orStop = (choose) => {
    try {
        return choose();
    } catch (error) {
        console.error(error.message);
        process.exit(2);
    }
};
/** With --look a page is loaded once, wide first. */
const lookViews = options.look ? orStop(() => lookWidths(views, options.view?.split(','))) : null;
const demo = await signIn();
const all = orStop(() =>
    pagesToCheck((options.fleet ? fleetPages : pages)(demo), {
        page: options.page,
        look: options.look,
        every: options.all,
    }),
);
const queue = (lookViews?.slice(0, 1) ?? views.filter((view) => chosen.includes(view.name))).flatMap((view) =>
    all.map((page) => ({ view, page })),
);
const jobs = queue.length;
if (options.shots) mkdirSync(options.shots, { recursive: true });
const found = [];

async function work(number) {
    const tab = await browser(`${process.env.AGENT_BROWSER_SESSION ?? 'sokmo-responsive'}-${number}`);
    const reply = async (paused) => {
        const { requestId, request, resourceType, responseStatusCode, responseHeaders = [] } = paused;
        const answer = Object.entries(tab.page?.answers ?? {}).find(([part]) => request.url.includes(part));
        if (answer && !responseStatusCode) {
            // A text is what a live stream sends.
            const [type, body] =
                typeof answer[1] === 'string'
                    ? ['text/event-stream', answer[1]]
                    : ['application/json', JSON.stringify(answer[1])];
            return tab.send('Fetch.fulfillRequest', {
                requestId,
                responseCode: 200,
                responseHeaders: [{ name: 'content-type', value: type }],
                body: Buffer.from(body).toString('base64'),
            });
        }
        const part = responseHeaders.some(({ name }) => name.toLowerCase() === 'x-inertia');
        const redirect = responseStatusCode >= 300 && responseStatusCode < 400;
        if (redirect || (resourceType !== 'Document' && !part)) return tab.send('Fetch.continueRequest', { requestId });
        const { body, base64Encoded } = await tab.send('Fetch.getResponseBody', { requestId });
        const html = base64Encoded ? Buffer.from(body, 'base64').toString() : body;
        await tab.send('Fetch.fulfillRequest', {
            requestId,
            responseCode: responseStatusCode,
            responseHeaders: responseHeaders.filter(({ name }) => !/^content-(length|encoding)$/i.test(name)),
            body: Buffer.from(tab.page ? (part ? rewritePart : rewrite)(html, tab.page) : html).toString('base64'),
        });
    };
    tab.on('Fetch.requestPaused', (paused) =>
        reply(paused).catch((error) => {
            // A page that polls had one on its way when the check went on to the next page.
            if (!/Invalid InterceptionId|Fetch domain is not enabled/.test(error.message)) throw error;
        }),
    );
    try {
        let current;
        for (let job = queue.shift(); job; job = queue.shift()) {
            const { view, page } = job;
            if (view !== current) {
                current = view;
                await setView(tab, view);
            }
            await checkPage(tab, page, view, found);
        }
    } finally {
        tab.close();
    }
}
await Promise.all(Array.from({ length: Math.min(4, Number(options.browsers)) }, (_, number) => work(number + 1)));

if (options.look) {
    if (options.usual) {
        const compared = compareLooks(looks);
        if (options.json) writeFileSync(options.json, JSON.stringify(compared, null, 1));
        for (const { fact, view, usual, values, others } of compared) {
            console.log(`\n${fact} at ${view}: ${usual} on ${values[0].pages} pages`);
            for (const { component: name, value, places, pages: on, example } of others)
                console.log(`    ${value}  ${name}  ${places} on ${on.length} pages, such as ${on[0]}  “${example}”`);
        }
    }
    const glyphs = new Set(looks.flatMap(({ glyph }) => glyph ?? []));
    const left = broken(looks, (owners) => component(owners, glyphs));
    if (options.json && !options.usual) writeFileSync(options.json, JSON.stringify(left, null, 1));
    for (const { fact, value, wanted, component: name, pages: on, example } of left)
        console.log(`${fact}: ${value} in ${name}, not ${wanted}  “${example}”  (${on.length}: ${on[0]})`);
    for (const { page, state, view, detail } of found)
        console.log(`broken  ${page}${state && ` › ${state}`} at ${view}  ${detail}`);
    console.log(`\n${jobs} pages in ${Math.round((Date.now() - started) / 1000)} s, ${looks.length} facts`);
    if (left.length + found.length) {
        console.error('These pages do not look like the others. Use the shared component, or see docs/responsive.md.');
        process.exit(1);
    }
    console.log('Every page keeps the one look.');
    process.exit(0);
}

/** The same thing on one page at five widths is one problem. */
const problems = new Map();
for (const { page, state, view, kind, el, detail } of found) {
    const key = [kind, page, state, el].join('|');
    const row = problems.get(key) ?? { kind, page, state, el, detail, views: [] };
    if (!row.views.includes(view)) row.views.push(view);
    problems.set(key, row);
}
const rows = [...problems.values()].sort((a, b) => a.kind.localeCompare(b.kind) || a.page.localeCompare(b.page));
if (options.json) writeFileSync(options.json, JSON.stringify(rows, null, 1));

const counts = Object.groupBy(rows, (row) => row.kind);
for (const row of rows.filter((row) => FAILS.includes(row.kind)))
    console.log(
        `${row.kind}  ${row.page}${row.state && ` › ${row.state}`}  ${row.el}  ${row.detail}  (${row.views.join(', ')})`,
    );
console.log(`\n${jobs} page views in ${Math.round((Date.now() - started) / 1000)} s`);
for (const [kind, list] of Object.entries(counts)) console.log(`${String(list.length).padStart(5)}  ${kind}`);
const failures = rows.filter((row) => FAILS.includes(row.kind)).length;
console.log(failures ? `\n${failures} fail the check.` : '\nNo page scrolls sideways.');
process.exit(failures ? 1 : 0);
