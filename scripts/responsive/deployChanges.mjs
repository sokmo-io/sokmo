/* What was new in a deploy that went live: with much, with little, and without a list. */

const ago = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString();

const commit = (n, title, author) => ({ sha: (0x8c1f2ab - n * 7919).toString(16).padStart(7, '0'), title, author });

const commits = [
    ['Ship gift cards', 'Sam'],
    ['Send the gift card by email', 'Sam'],
    ['Check the balance before the order is paid', 'Jo'],
    ['Round prices the same way everywhere', 'Jo'],
    ['Show the balance on the account page', 'Sam'],
    ['Name the columns of the export', 'Jo'],
].map(([title, author], n) => commit(n, title, author));

const side = (minutes, ms, failed = 0) => ({ minutes, checks: minutes, failed, ms });

export const full = {
    source: 'listed',
    commits,
    total: commits.length,
    files: { total: 42, app: 28, tests: 9, pages: 4, database: 1, more: false },
    keys: [
        { name: 'GIFT_CARD_KEY', what: 'new', by: 'Sam', agent: false, at: ago(63) },
        { name: 'MAIL_FROM_NAME', what: 'changed', by: 'Jo', agent: false, at: ago(1500) },
    ],
    more_keys: 0,
    php: [],
    migrations: { names: ['2026_12_20_101500_create_gift_cards_table'], count: 1 },
    compare_url: 'https://github.com/acme/shop/compare/4e7a9d0...8c1f2ab',
    before: { sha: '4e7a9d0', message: 'Faster search page', deployment: null, live_ms: 3 * 864e5 },
    live: true,
    live_from: ago(47),
    live_until: null,
    next: null,
    health: { verdict: 'same', before: side(60, 118), now: side(47, 124) },
};

const longTitle =
    'fix(checkout): keep the customer’s delivery address and discount code when the payment provider sends them back to an expired session (#4107)';
const longName = 'Alexandra Featherstone-Richardson of the platform team';

const many = {
    ...full,
    commits: Array.from({ length: 250 }, (_, n) =>
        commit(n, n % 3 ? commits[n % 6].title : longTitle, n % 4 ? commits[n % 6].author : longName),
    ),
    total: 2047,
    files: { total: 300, app: 181, tests: 96, pages: 20, database: 3, more: true },
    keys: Array.from({ length: 60 }, (_, n) => ({
        name: n % 3 ? `ORDER_EXPORT_BUCKET_${n}` : `PAYMENT_PROVIDER_WEBHOOK_SIGNING_SECRET_FOR_THE_EUROPEAN_SHOP_${n}`,
        what: ['new', 'changed', 'removed', 'set'][n % 4],
        by: n % 2 ? longName : 'Claude Code on the build machine',
        agent: n % 2 === 0,
        at: ago(90 + n * 400),
    })),
    more_keys: 12,
    php: [
        { what: 'PHP 8.4 to 8.5', by: longName, at: ago(300) },
        {
            what: 'Memory for a request from 128 MB to 512 MB, upload size from 8 MB to 64 MB, commands from blocked to allowed',
            by: 'Jo',
            at: ago(320),
        },
    ],
    migrations: {
        names: Array.from(
            { length: 14 },
            (_, n) =>
                `2026_12_20_1015${n + 10}_add_the_delivery_window_and_the_preferred_carrier_to_customer_orders_table`,
        ),
        count: 31,
    },
    before: { ...full.before, message: longTitle },
    health: { verdict: 'failing', before: side(1440, 1180), now: side(1440, 2350, 38) },
};

const none = { commits: [], total: 0, files: null, keys: [], php: [], migrations: { names: [], count: 0 } };

const steps = [
    ['download', 'Download the release', 2100],
    ['link_shared', 'Link .env and storage', 60],
    ['migrate', 'Run migrations', 900],
    ['switch', 'Switch to the new release', 50],
    ['restart', 'Restart the app and workers', 5800],
    ['schedule_interrupt', 'Restart the scheduler', 290],
    ['health_check', 'Check the site is up', 1600],
].map(([key, label, duration_ms], n) => ({
    position: n + 1,
    key,
    label,
    status: 'ok',
    duration_ms,
    typical_duration_ms: key === 'restart' ? 1000 : duration_ms - 40,
}));

const deployment = {
    sha: '8c1f2ab',
    message: 'Ship gift cards',
    branch: 'main',
    actor: 'Sam',
    trigger: 'push',
    duration_ms: 6800,
    started_at: ago(47),
};

export function deployPages(id, shop) {
    const page = (name, changes, more = {}) => ({
        name: `deployment-${name}`,
        path: `/deployments/${id}`,
        ...more,
        props: {
            site: { status: 'up', release_unknown: false },
            deployment,
            steps,
            can_deploy: true,
            rollback_sha: '4e7a9d0',
            changes,
            ...more.props,
        },
    });
    const back = {
        commits: 6,
        titles: commits.slice(0, 3).map((one) => one.title),
        deploys: 1,
        migrations: full.migrations,
        keys: ['GIFT_CARD_KEY', 'MAIL_FROM_NAME'],
        more_keys: 0,
        php: [],
    };
    const dialog = (name, answer) => ({
        name: `rollback-${name}`,
        path: `/sites/${shop}?confirm=rollback`,
        props: {
            can_deploy: true,
            site: { release_id: 2 },
            rollback_target: {
                release_id: 1,
                live_id: 2,
                sha: '4e7a9d0'.padEnd(40, '0'),
                message: 'Faster search page',
                built_with: null,
            },
        },
        answers: { '/rollback': answer },
    });
    return [
        page('live', full),
        page('live-log', full, { press: ['Open the log'] }),
        page('many', many, {
            props: {
                deployment: { ...deployment, message: `${longTitle}\n\nMore about it.`, actor: longName },
                site: { status: 'up', release_unknown: false },
            },
        }),
        page('many-open', many, { press: ['246 more'] }),
        page('one-commit', {
            ...full,
            ...none,
            commits: commits.slice(0, 1),
            total: 1,
            files: { total: 3, app: 2, tests: 1, pages: 0, database: 0, more: false },
        }),
        page('one-commit-young', { ...full, ...none, commits: commits.slice(0, 1), total: 1, health: null }),
        page('first', { ...full, ...none, source: 'first', before: null, health: null, compare_url: null }),
        page('pending', { ...full, ...none, source: 'pending', health: null, live_from: ago(0) }),
        page('github-silent', { ...full, commits: [], total: 0, files: null, source: 'missing' }),
        page('rewritten', { ...full, ...none, source: 'rewritten' }),
        page('went-back', { ...full, ...none, source: 'rollback', compare_url: null }),
        page('replaced', {
            ...full,
            live: false,
            live_until: ago(5),
            next: { id: 'a', sha: '9d0e1f2', message: 'Fix the total of a gift card' },
        }),
        page('live-but-down', full, {
            props: { deployment, site: { status: 'down', release_unknown: false } },
        }),
        dialog('dialog', back),
        dialog('dialog-little', { ...back, commits: null, titles: [], migrations: none.migrations, keys: [] }),
    ];
}
