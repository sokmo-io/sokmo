// Protection of a site, in each of its states, and the page over all sites.

const HOUR = 36e5;
const DAY = 24 * HOUR;
const ago = (time) => new Date(Date.now() - time).toISOString();

/** The hour that runs now: always a part of today. */
const thisHour = new Date(Math.floor(Date.now() / HOUR) * HOUR).toISOString();

const limits = {
    on: true,
    needs: null,
    behind: null,
    sign_in: {
        on: true,
        path: '/login',
        per_minute: 5,
        steps: [3, 5, 10, 15, 20, 30, 45, 60],
        only_watches: false,
        unseen: null,
    },
    site: { on: true, per_minute: 300, steps: [60, 120, 300, 600, 1200, 2000, 3000, 6000] },
};

const quiet = {
    mode: 'on',
    since: ago(9 * DAY),
    web_server: 'nginx',
    watch: null,
    scanners: { on: true, has: [] },
    limits,
    hours: [{ at: thisHour, through: 8420 }],
    counted_at: ago(6e4),
    allowed: [],
    alert: null,
};

const allowed = [
    { id: 'a1', what: 'address', value: '203.0.113.80', check: 'sign_in', by: 'Alex', at: ago(2 * DAY) },
    { id: 'a2', what: 'path', value: '/customer-portal/invoices/export/*', check: 'site', by: 'Sam', at: ago(DAY) },
];
const fifty = Array.from({ length: 50 }, (_, at) => ({
    id: `m${at}`,
    what: 'address',
    value: `2001:db8:4f21:8c1:77ab:a24:19:${at + 1}`,
    check: at % 2 ? 'site' : 'sign_in',
    by: 'Alexandra Konstantinopoulou-Montgomery',
    at: ago(at * HOUR),
}));

const line = (check, count, more = {}) => ({
    check,
    count,
    paths: { wordpress: ['/wp-login.php', '/xmlrpc.php'], secret_files: ['/.env', '/.git/config'] }[check] ?? [
        { sign_in: '/login', site: '/customer-portal/invoices/export', database_tools: '/phpmyadmin/index.php' }[check],
    ],
    addresses: ['203.0.113.24'],
    address_count: 1,
    last: ago(4 * 6e4),
    always: check === 'secret_files',
    allow: null,
    ...more,
});
/** Two lines, because the web server of a PHP site refuses other scripts in every mode. */
const wordpress = (count) => {
    const more = { address_count: 38, addresses: Array.from({ length: 20 }, (_, at) => `203.0.113.${at + 10}`) };
    const pages = Math.floor(count / 5);
    return [
        line('wordpress', count - pages, { ...more, always: true }),
        line('wordpress', pages, {
            ...more,
            paths: ['/wp-admin/', '/wp-json/wp/v2/users'],
            allow: { what: 'pages', check: 'wordpress' },
        }),
    ];
};

const asked = { asked_at: ago(0), zone: 'UTC', since: ago(6 * HOUR), silence: null, cut: false };
const seen = (more = {}) => ({
    '/protection/seen': { ...asked, lines: [], bars: null, busiest: [], question: null, ...more },
});

const three = ['203.0.113.24', '203.0.113.61', '2001:db8:4f21:8c1::/64'];
const often = {
    lines: [
        line('sign_in', 1265, {
            addresses: three,
            address_count: 3,
            allow: { what: 'address', check: 'sign_in', addresses: three },
        }),
        ...wordpress(121),
        line('secret_files', 41),
    ],
    bars: {
        check: 'sign_in',
        minutes: 5,
        from: ago(2 * HOUR),
        counts: [0, 0, 1, 0, 0, 0, 2, 0, 0, 40, 113, 150, 186, 170, 122, 98, 105, 77, 60, 54, 41, 27, 12, 7],
    },
    busiest: [
        { address: three[0], most: 28 },
        { address: three[1], most: 22 },
        { address: three[2], most: 17 },
    ],
};

const refusals = {
    hours: [{ at: thisHour, through: 8420, wordpress: 121, secret_files: 41, sign_in: 19, site: 3 }],
    allowed,
};
const refusedLines = [
    ...wordpress(121),
    line('secret_files', 41),
    line('sign_in', 19, { allow: { what: 'address', check: 'sign_in', addresses: ['203.0.113.24'] } }),
    line('site', 3, { allow: { what: 'address', check: 'site', addresses: ['203.0.113.24'] } }),
];

const week = (found) => Array.from({ length: 7 }, (_, at) => ({ at: ago((at + 0.5) * DAY), through: 7102, ...found }));
const over = { started_at: ago(7.2 * DAY), ends_at: ago(0.2 * DAY), over: true };
const question = {
    check: 'sign_in',
    address: '203.0.113.80',
    count: 46,
    days: [7, 6, 5, 4, 3, 2, 1]
        .map((at) => new Date(Date.now() - at * DAY))
        .filter((date) => date.getUTCDay() % 6 > 0)
        .map((date, at) => ({ day: date.toISOString().slice(0, 10), count: [9, 11, 8, 10, 8][at] })),
    hours: [9],
    weekend: false,
};
const people = {
    lines: [...wordpress(910), line('secret_files', 248), line('sign_in', 46)],
    question,
    since: over.started_at,
};

const alert = {
    check: 'sign_in',
    since: ago(1.2 * HOUR),
    refused: 1265,
    addresses: 3,
    before: 46,
    before_days: 7,
};
const farMore = { ...refusals, hours: [{ at: thisHour, through: 8420, wordpress: 121, sign_in: 1265 }], alert };
const waits = (needs, behind = null) => ({ limits: { ...limits, needs, behind } });

/** What one state changes: the prop, what the server answers, and what is pressed first. */
const states = {
    off: [{ mode: 'off', hours: [], counted_at: null }],
    'watch-first': [
        {
            mode: 'watch',
            hours: [],
            counted_at: null,
            watch: { started_at: ago(6e5), ends_at: ago(-7 * DAY + 6e5), over: false },
        },
        seen({ since: ago(6e5) }),
    ],
    watch: [
        {
            mode: 'watch',
            hours: week({ wordpress: 58, secret_files: 15, sign_in: 7 }).slice(0, 3),
            watch: { started_at: ago(2.6 * DAY), ends_at: ago(-4.4 * DAY), over: false },
        },
        seen({ lines: [...wordpress(174), line('secret_files', 45), line('sign_in', 21)], since: ago(2.6 * DAY) }),
    ],
    over: [{ mode: 'watch', watch: over, hours: week({ wordpress: 130, secret_files: 35, sign_in: 7 }) }, seen(people)],
    'over-scanners': [
        { mode: 'watch', watch: over, hours: week({ wordpress: 130, secret_files: 35 }) },
        seen({ lines: [...wordpress(910), line('secret_files', 245)], since: over.started_at }),
    ],
    quiet: [{}, seen()],
    // Watch counted some of this hour.
    'just-on': [
        {
            since: ago(6e5),
            hours: [{ at: thisHour, through: 420, wordpress: 5, secret_files: 2, only_counted: true }],
        },
        seen({ lines: [...wordpress(5), line('secret_files', 2)] }),
    ],
    'off-waits': [{ mode: 'off', hours: [], allowed: [], off_waits: true }],
    'older-agent': [
        {
            mode: 'watch',
            hours: [],
            counted_at: null,
            watch: { started_at: ago(6e5), ends_at: ago(-7 * DAY + 6e5), over: false },
            needs_agent: 'This needs sokmo-agent 0.16.0 or newer. The server installs it by itself within a day.',
        },
    ],
    refusals: [refusals, seen({ lines: refusedLines })],
    busy: [
        {
            hours: [{ at: thisHour, through: 12_842_310, wordpress: 1_214_906, secret_files: 98_120, site: 12_204 }],
        },
        seen({
            lines: [
                ...wordpress(1_214_906),
                line('secret_files', 98_120),
                line('site', 12_204, {
                    address_count: 2140,
                    addresses: Array.from({ length: 20 }, (_, at) => `2001:db8:4f21:8c1:77ab:a24:19:${at + 1}`),
                    allow: { what: 'path', path: '/customer-portal/invoices/export' },
                }),
            ],
        }),
    ],
    // Turned on while the question is open.
    open: [
        {
            ...refusals,
            limits: { ...limits, sign_in: { ...limits.sign_in, only_watches: true, unseen: 'livewire' } },
        },
        seen({ lines: refusedLines, question, since: ago(6 * HOUR) }),
    ],
    // Still open when the server has forgotten who it was.
    'open-forgotten': [
        { ...refusals, limits: { ...limits, sign_in: { ...limits.sign_in, only_watches: true } } },
        seen({ lines: refusedLines }),
    ],
    'far-more': [farMore, seen(often)],
    'real-address': [
        { ...waits('real_address', 'cloudflare'), hours: [{ at: thisHour, through: 8420, wordpress: 121 }] },
        seen({ lines: wordpress(121) }),
    ],
    caddy: [
        { ...waits('nginx'), web_server: 'caddy', hours: [{ at: thisHour, through: 8420, wordpress: 121 }] },
        seen({ lines: wordpress(121) }),
    ],
    'own-wordpress': [
        {
            scanners: { on: true, has: ['wordpress', 'database_tools'] },
            hours: [{ at: thisHour, through: null, secret_files: 41 }],
        },
        seen({ lines: [line('secret_files', 41)] }),
    ],
    // The code of the app was not read yet.
    unread: [{ scanners: { on: true, has: [], unread: true }, hours: [{ at: thisHour, through: 8420 }] }, seen()],
    silence: [refusals, seen({ silence: 'no_answer', since: null })],
    cut: [refusals, seen({ lines: refusedLines, cut: true })],
    fifty: [{ ...refusals, allowed: fifty }, seen({ lines: refusedLines })],
    // Dialogs, open.
    'dialog-allow': [
        refusals,
        seen({ lines: refusedLines.filter(({ check }) => check === 'sign_in') }),
        ['Allow Sign-in tries', 'Sign-in tries', 'Allow'],
    ],
    'dialog-allow-3': [farMore, seen(often), ['Allow the 3 addresses']],
    'dialog-raise': [farMore, seen(often), ['Raise the limit']],
    'dialog-fifty': [{ ...refusals, allowed: fifty }, seen({ lines: refusedLines }), ['Show all 50']],
};

const servers = [
    { name: 'web-1', provider: 'digitalocean' },
    { name: 'customer-support-production-europe-2', provider: 'hetzner' },
];
const names = ['Shop', 'Blog', 'Customer support portal of Acme Logistics Europe', 'Orders', 'Partners'];
const site = (at) => ({
    id: `s${at}`,
    name: names[at % 5],
    domain:
        at === 2 ? 'customer-support-portal-staging.acme-logistics-europe.example.com' : `site-${at + 1}.example.com`,
});
const some = (total, kind) => ({
    total,
    sites: Array.from({ length: Math.min(3, total) }, (_, at) => site(kind * 3 + at)),
});

/** The page over all sites, with so many of them on, in Watch and off. */
function list(on, watch, off, needs = [0, 0, 0]) {
    const total = on + watch + off;
    const [alerts, look, ready] = needs.map(some);
    return {
        counts: { on, watch, off, off_waits: 0 },
        needs: {
            alerts: {
                total: alerts.total,
                sites: alerts.sites.map((one) => ({
                    site: one,
                    check: 'sign_in',
                    refused: 1265,
                    before: 46,
                    before_days: 7,
                })),
            },
            to_look_at: look,
            ready,
        },
        sites: {
            rows: Array.from({ length: Math.min(50, total) }, (_, at) => ({
                ...site(at),
                // The agent of its server is too old.
                mode: at === 1 && total > 9 ? null : at < off ? 'off' : at < off + watch ? 'watch' : 'on',
                server: servers[at % 2],
            })),
            page: 1,
            pages: Math.ceil(total / 50),
        },
        only: null,
    };
}

const only = (more) => ({
    ...list(1, 0, 0),
    only: {
        site: { id: 's0', name: 'shop', runtime: 'php', favicon_url: null },
        protection: { ...quiet, ...refusals, ...more },
    },
});

const lists = {
    1: only({}),
    '1-off': only({ mode: 'off', hours: [] }),
    '1-off-waits': only({ mode: 'off', hours: [], off_waits: true }),
    2: list(1, 0, 1),
    '2-off-waits': {
        ...list(1, 0, 1),
        counts: { on: 1, watch: 0, off: 0, off_waits: 1 },
        sites: {
            rows: [
                { ...site(2), mode: 'off_waits', server: servers[1] },
                { ...site(1), mode: 'on', server: servers[0] },
            ],
            page: 1,
            pages: 1,
        },
    },
    3: list(1, 1, 1, [1, 0, 0]),
    4: list(4, 0, 0),
    10: list(6, 3, 1, [0, 1, 1]),
    400: list(212, 14, 174, [1, 5, 12]),
};

export function protectionPages(longSite) {
    const path = `/sites/${longSite}/settings`;
    const page = ([protection, answers, press], props = {}) => ({
        path,
        props: {
            tab: 'protection',
            site: { protection: protection.mode ?? 'on', setup_status: 'ok', setup_waiting: false },
            protection: { ...quiet, ...protection },
            ...props,
        },
        ...(answers && { answers }),
        ...(press && { press }),
    });
    return [
        ...Object.entries(states).map(([name, state]) => ({ name: `site-protection-${name}`, ...page(state) })),
        { name: 'site-protection-member', ...page([refusals], { can_manage: false }) },
        ...Object.entries(lists).map(([many, props]) => ({
            name: `sites-protection-${many}`,
            path: '/sites',
            component: 'Sites/Protection',
            props,
        })),
    ];
}
