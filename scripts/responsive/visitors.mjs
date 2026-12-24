/* What visitors without a site get: every answer on the settings of a server, and what follows from it on a site. */

const longName = 'customer-support-and-warehouse-synchronisation-portal';
const longDomain = 'customer-support.europe.acme-logistics.example.com';
const option = (id, name, domain) => ({ id, name, domain });
const sites = [
    option('long', longName, longDomain),
    ...['admin', 'api', 'billing', 'blog', 'bookings', 'docs', 'search', 'shop'].map((name) =>
        option(name, name, `${name}.example.com`),
    ),
];

const answer = (kind, over = {}) => ({ answer: kind, site: null, to: null, page: null, ...over });
const own = {
    title: 'Customer support and warehouse returns of Acme Logistics Europe are here soon',
    text: 'We move to a new home and are back on Monday.\nQuestions? hello@customer-support.europe.acme-logistics.example.com',
    logo: null,
};
const visitors = (address, domain, over = {}) => ({ visitors: { waiting: false, address, domain, sites, ...over } });

export const visitorPages = ({ server, site }) => {
    const settings = `/servers/${server}/settings`;
    const ask = 'A domain points here';
    return [
        {
            name: 'visitors',
            path: settings,
            props: visitors(answer('page'), answer('page', { page: own })),
            open: ['Somebody opens', ask, 'Edit page'],
        },
        {
            name: 'visitors-site',
            path: settings,
            props: visitors(answer('nothing'), answer('site', { site: 'long' }), { waiting: true }),
            open: ['Somebody opens', ask],
        },
        {
            name: 'visitors-send',
            path: settings,
            props: visitors(
                answer('send', { to: 'https://www.example.com' }),
                answer('send', { to: `https://returns-and-repairs.${longDomain}/welcome/${'path/'.repeat(20)}` }),
            ),
            open: ['Somebody opens', ask],
        },
        // Nobody has chosen, and then somebody begins to. A phone has its answers in a sheet, which `open` shows.
        { name: 'visitors-today', path: settings, props: visitors(null, null), open: [ask] },
        { name: 'visitors-unsaved', path: settings, props: visitors(null, null), press: ['Send on'] },
        {
            name: 'visitors-editor',
            path: settings,
            props: visitors(answer('page'), answer('page', { page: own })),
            press: [ask, 'Edit page'],
        },
        {
            name: 'visitors-older-agent',
            path: settings,
            props: { server: { agent_version: '0.14.0' }, ...visitors(null, null, { agent_needed: '0.15.0' }) },
        },
        { name: 'visitors-root', path: settings, props: { server: { ssh_user: 'root' }, ...visitors(null, null) } },
        {
            name: 'visitors-read-only',
            path: settings,
            props: { can_manage: false, ...visitors(answer('page', { page: own }), answer('site', { site: 'long' })) },
            open: [ask],
        },
        {
            name: 'default-site',
            path: `/sites/${site}`,
            props: { site: { default_for: ['domain'] } },
            open: ['Details'],
        },
        {
            name: 'default-site-settings',
            path: `/sites/${site}/settings`,
            props: { site: { default_for: ['address', 'domain'] }, instead_sites: sites },
        },
        {
            name: 'default-site-removal',
            path: `/sites/${site}/settings`,
            props: { site: { default_for: ['address', 'domain'] }, instead_sites: sites },
            press: ['Delete site', 'Continue'],
        },
    ];
};
