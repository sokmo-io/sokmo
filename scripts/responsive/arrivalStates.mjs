// How visitors arrive: straight, through Cloudflare or through somebody's own proxies, on the settings of a site.

const main = 'customer-support-portal-staging.acme-logistics-europe.example.com';
const names = [main, `www.${main}`, 'shop.example.net'];

/** What the page and the check of the domains say. `behind` is one word for each domain. */
function arrives(behind, more = {}) {
    const domains = behind.map((seen, at) => ({ name: names[at], main: at === 0, behind: seen }));
    const [first] = behind.filter(Boolean);
    return {
        props: {
            site: { domain: main },
            domains: { others: domains.slice(1).map(({ name }) => ({ name, role: 'serve' })) },
            arrival: {
                how: 'direct',
                proxies: [],
                domains,
                suggested: first ? (first === 'cloudflare' ? 'cloudflare' : 'proxies') : null,
                mixed: behind.includes('cloudflare') && behind.includes('other'),
                blocked: null,
                ...more,
            },
        },
        answers: {
            '/domains': domains.map(({ name, behind }) => ({
                name,
                behind,
                state: behind ? 'proxied' : 'live',
                addresses: [],
                records: [],
                wrong: [],
            })),
        },
    };
}

const own = (networks) => ({
    how: 'proxies',
    proxies: networks.map((network) => ({ network, private: network.startsWith('10.') })),
});
const many = Array.from({ length: 50 }, (_, at) => `2001:db8:4f21:8c1:77ab:a24:19:${at + 1}`);
/** The first is the row on a phone, the second the button on a larger screen. */
const press = ['How visitors arrive', 'Change how visitors arrive'];

const states = {
    cloudflare: { ...arrives(['cloudflare']), open: ['Set up Cloudflare'] },
    some: arrives(['cloudflare', null, null]),
    mixed: arrives(['cloudflare', 'cloudflare', 'other']),
    'too-old': arrives(['cloudflare'], {
        blocked: 'This needs sokmo-agent 0.16.0 or newer. The server installs it by itself within a day.',
    }),
    set: arrives(['cloudflare'], { how: 'cloudflare' }),
    'set-mixed': arrives(['cloudflare', 'cloudflare', 'other'], { how: 'cloudflare' }),
    // The dialog, open.
    quiet: { ...arrives([null]), press },
    proxy: { ...arrives(['other']), press: ['Set up the proxy'] },
    'set-too-old': {
        ...arrives(['cloudflare'], { how: 'cloudflare', blocked: 'Switch this server to the Sokmo agent first.' }),
        press,
    },
    'own-wrong': { ...arrives(['other'], own(['203.0.113.10', '10.20.0.0/16', '0.0.0.0/0'])), press },
    'own-50': { ...arrives(['other'], own(many)), press: [...press, 'Show all 50'] },
};

export function arrivalPages(site) {
    const path = `/sites/${site}/settings`;
    const member = arrives(['cloudflare']);
    member.props.can_manage = false;
    return Object.entries({ ...states, member }).map(([name, state]) => ({
        name: `site-arrival-${name}`,
        path,
        ...state,
    }));
}
