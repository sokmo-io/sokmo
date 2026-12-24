/** The Security page of a server and of all servers, in the states that the demo data does not have. */
const ago = (hours) => new Date(Date.now() - hours * 3_600_000).toISOString();
const source = (name, url) => ({ name, url });
const longApp = 'customer-support-and-warehouse-returns-frankfurt-production';

/** As in `crates/sokmo-engine/src/security/checks.rs`. */
const everyCheck = [
    {
        key: 'keys_only',
        group: 'sign_in',
        title: 'Only keys open the server',
        why: 'Passwords can be guessed. Keys cannot.',
        sources: [
            source('OpenSSH, sshd_config', 'https://man.openbsd.org/sshd_config'),
            source(
                'CIS Benchmark for Ubuntu 24.04',
                'https://github.com/ComplianceAsCode/content/blob/master/controls/cis_ubuntu2404.yml',
            ),
        ],
    },
    {
        key: 'keys',
        group: 'sign_in',
        title: 'Every key has a name, and is used',
        why: 'A key keeps working after a person or a laptop has left.',
        sources: [
            source('Ubuntu, user management', 'https://ubuntu.com/server/docs/how-to/security/user-management/'),
            source(
                'CIS Benchmark for Ubuntu 24.04',
                'https://github.com/ComplianceAsCode/content/blob/master/controls/cis_ubuntu2404.yml',
            ),
        ],
    },
    {
        key: 'full_rights',
        group: 'sign_in',
        title: 'Only known people have full rights',
        why: 'Whoever has full rights can read and change everything on the server.',
        sources: [
            source('Ubuntu, user management', 'https://ubuntu.com/server/docs/how-to/security/user-management/'),
            source(
                'CIS Benchmark for Ubuntu 24.04',
                'https://github.com/ComplianceAsCode/content/blob/master/controls/cis_ubuntu2404.yml',
            ),
        ],
    },
    {
        key: 'ports',
        group: 'network',
        title: 'Only the ports that are needed are open',
        why: 'Each open port is one more program that strangers can try.',
        sources: [
            source('Ubuntu, firewall', 'https://ubuntu.com/server/docs/how-to/security/firewalls/'),
            source(
                'CIS Benchmark for Ubuntu 24.04',
                'https://github.com/ComplianceAsCode/content/blob/master/controls/cis_ubuntu2404.yml',
            ),
        ],
    },
    {
        key: 'databases',
        group: 'network',
        title: 'No database answers the internet',
        why: 'A database that answers the internet can be attacked directly.',
        sources: [
            source(
                'OWASP, database security',
                'https://cheatsheetseries.owasp.org/cheatsheets/Database_Security_Cheat_Sheet.html',
            ),
            source('PostgreSQL, connections', 'https://www.postgresql.org/docs/18/runtime-config-connection.html'),
            source('MySQL, security guidelines', 'https://dev.mysql.com/doc/refman/8.4/en/security-guidelines.html'),
        ],
    },
    {
        key: 'wrong_sign_ins',
        group: 'network',
        title: 'Repeated wrong sign-ins are blocked',
        why: 'Without a limit, a stranger can try again and again.',
        sources: [
            source(
                'OWASP, authentication',
                'https://cheatsheetseries.owasp.org/cheatsheets/Authentication_Cheat_Sheet.html',
            ),
            source('OpenSSH 9.8', 'https://www.openssh.org/txt/release-9.8'),
        ],
    },
    {
        key: 'security_updates',
        group: 'updates',
        title: 'Security updates install by themselves',
        why: 'Known holes are used within days. The fix has to be faster.',
        sources: [
            source('Ubuntu, automatic updates', 'https://ubuntu.com/server/docs/how-to/software/automatic-updates/'),
            source(
                'CIS Benchmark for Ubuntu 24.04',
                'https://github.com/ComplianceAsCode/content/blob/master/controls/cis_ubuntu2404.yml',
            ),
        ],
    },
    {
        key: 'restart',
        group: 'updates',
        title: 'No restart waits',
        why: 'A new kernel protects the server only after a restart.',
        sources: [
            source('Ubuntu, automatic updates', 'https://ubuntu.com/server/docs/how-to/software/automatic-updates/'),
        ],
    },
    {
        key: 'versions',
        group: 'updates',
        title: 'Everything still gets fixes',
        why: 'Nobody repairs holes in a version that is too old.',
        sources: [
            source('Ubuntu, release cycle', 'https://ubuntu.com/about/release-cycle'),
            source('PHP, supported versions', 'https://www.php.net/supported-versions.php'),
            source('PostgreSQL, versions', 'https://www.postgresql.org/support/versioning/'),
            source('MySQL, releases', 'https://dev.mysql.com/doc/refman/8.4/en/mysql-releases.html'),
        ],
    },
    {
        key: 'site_files',
        group: 'sites',
        title: 'Each site keeps its files to itself',
        why: 'One broken site must not read the files and passwords of another.',
        sources: [
            source('Ubuntu, user management', 'https://ubuntu.com/server/docs/how-to/security/user-management/'),
            source(
                'OWASP, secrets',
                'https://cheatsheetseries.owasp.org/cheatsheets/Secrets_Management_Cheat_Sheet.html',
            ),
        ],
    },
    {
        key: 'error_pages',
        group: 'sites',
        title: 'Error pages show no secrets',
        why: 'In debug mode, an error page can show passwords to every visitor.',
        sources: [
            source('Laravel, debug mode', 'https://laravel.com/docs/13.x/deployment#debug-mode'),
            source('OWASP, Laravel', 'https://cheatsheetseries.owasp.org/cheatsheets/Laravel_Cheat_Sheet.html'),
        ],
    },
    {
        key: 'certificates',
        group: 'sites',
        title: 'Every site has HTTPS with a good certificate',
        why: 'Without HTTPS, others on the way can read along.',
        sources: [
            source(
                'OWASP, transport layer security',
                'https://cheatsheetseries.owasp.org/cheatsheets/Transport_Layer_Security_Cheat_Sheet.html',
            ),
            source('Let’s Encrypt', 'https://letsencrypt.org/docs/integration-guide/'),
        ],
    },
    {
        key: 'backups',
        group: 'data',
        title: 'A backup is somewhere else, and locked',
        why: 'When the server is lost, a backup on the same server is lost with it.',
        sources: [source('CISA, StopRansomware guide', 'https://www.cisa.gov/stopransomware/ransomware-guide')],
    },
    {
        key: 'restore_tests',
        group: 'data',
        title: 'A backup was put back as a test',
        why: 'A backup that nobody has tried is only a hope.',
        sources: [source('CISA, StopRansomware guide', 'https://www.cisa.gov/stopransomware/ransomware-guide')],
    },
];
const facts = [
    { text: 'Passwords are off, also for root' },
    { text: '4 keys of 3 people' },
    { text: 'root and the Sokmo agent' },
    { text: '22, 80 and 443' },
    { text: 'PostgreSQL answers only on this server' },
    { text: 'For 1 hour after 5 tries' },
    { text: 'Last one', at: ago(6) },
    { text: 'Runs since', at: ago(288) },
    { text: 'PHP 8.5 until December 2029' },
    { text: '3 sites, 3 users' },
    { text: 'Debug mode is off on 2 Laravel sites' },
    { text: 'The next one renews', at: ago(-500) },
    { text: 'Last one', at: ago(10) },
    { text: 'On', at: ago(90) },
];
const checks = (states = {}) =>
    everyCheck.map((check, index) => ({
        ...check,
        state: states[index + 1] ?? 'fine',
        fact: states[index + 1] ? null : facts[index],
        since: { at: ago(400), first: true },
    }));

const picture = (changes = {}) => ({
    web: true,
    ssh_port: 22,
    ports: [],
    more_ports: 0,
    sites: ['shop', 'admin', 'api'].map((name) => ({ name, favicon_url: null })),
    sites_total: 3,
    people: [
        { name: 'Alex Morgan', used_at: ago(2) },
        { name: 'Maria Chen', used_at: ago(60) },
        { name: 'Jonas Lind', used_at: ago(400) },
    ],
    people_total: 3,
    programs: ['Ubuntu 24.04', 'Nginx', 'PHP 8.5', 'PostgreSQL 18'],
    updated_at: ago(6),
    backup_at: ago(10),
    tested_at: ago(90),
    backups: true,
    ...changes,
    groups: { sign_in: 'fine', network: 'fine', updates: 'fine', sites: 'fine', data: 'fine', ...changes.groups },
});
const thing = (key, kind, title, why, seen, since, changes = {}) => {
    const check = everyCheck.find((one) => one.key === key);
    const step = { say: 'Closes the port in the firewall.', command: 'sudo ufw delete allow 8080/tcp' };
    return {
        check: key,
        group: check.group,
        kind,
        title,
        why,
        sources: check.sources,
        since: since && { at: ago(since), first: false },
        step,
        items: [{ subject: kind, label: title, seen, step }],
        ...changes,
    };
};
const password = thing(
    'keys_only',
    'password_sign_in',
    'Password sign-in is on',
    'Passwords can be guessed. Keys cannot.',
    [{ text: 'PasswordAuthentication yes', code: true }, { text: 'For root and maria' }],
    49,
);
const port = thing(
    'ports',
    'open_port',
    'Port 8080 is open to everyone',
    'None of your sites needs it.',
    [{ text: '8080 node', code: true }, { text: 'Started by root, not by a site' }],
    128,
);
const accepted = {
    id: 'accepted',
    group: 'network',
    title: 'Port 8080 is open to everyone',
    reason: 'The label printer needs it until the move in March.',
    by: 'Maria Chen',
    at: ago(120),
    until: ago(-2300),
    there: true,
};
const report = (changes = {}, detail = {}) => ({
    agent_needed: null,
    looked_at: ago(0.07),
    watched_since: ago(900),
    looking: false,
    failed_at: null,
    old: false,
    count: detail?.things?.length ?? 0,
    unread: 0,
    detail: detail && { checks: checks(), things: [], accepted: [], picture: picture(), ...detail },
    ...changes,
});
/** The buttons whose dialogs are looked at too, by the name of the state. */
const openers = {
    two: ['Accept', 'Show the command'],
    many: ['What to do'],
    accepted: ['Change'],
};
const open = [{ port: '8080', accepted: false }];
const two = {
    checks: checks({ 1: 'look', 4: 'look' }),
    things: [password, port],
    picture: picture({ ports: open, groups: { sign_in: 'look', network: 'look' } }),
};
const longPicture = {
    sites: Array.from({ length: 4 }, (_, index) => ({ name: `${longApp}-${index}`, favicon_url: null })),
    sites_total: 41,
    people: [
        { name: 'Maximiliane Oberhofer-Wintergerst', used_at: ago(2) },
        { name: 'alexandria.montgomery-fitzgerald@acme-logistics-laptop', used_at: null },
        { name: 'Jonas Lind', used_at: ago(400) },
        { name: 'No name', used_at: null },
    ],
    people_total: 15,
    programs: ['Ubuntu 24.04', 'Nginx', 'PHP 8.3', 'PHP 8.4', 'PHP 8.5', 'PostgreSQL 18', 'MariaDB 11.8'],
};
const sites = Array.from({ length: 12 }, (_, index) => {
    const step = { href: '/sites', label: 'Open Environment' };
    return {
        subject: String(index),
        label: `${longApp}-${index}`,
        seen: [{ text: 'APP_DEBUG=true', code: true }],
        step,
    };
});
const many = {
    checks: checks({ 1: 'look', 4: 'look', 6: 'not_read', 11: 'look', 13: 'look' }),
    things: [
        password,
        port,
        thing(
            'error_pages',
            'debug_mode',
            '12 sites have debug mode on',
            'In debug mode, an error page can show passwords to every visitor.',
            [],
            20,
            {
                step: null,
                items: sites,
            },
        ),
        thing(
            'backups',
            'no_schedule',
            `${longApp} has no backup schedule`,
            'When the server is lost, a backup on the same server is lost with it.',
            [{ text: 'There is none yet' }],
            null,
            {
                step: { href: '/backups', label: 'Open Backups' },
            },
        ),
    ],
    accepted: [
        {
            ...accepted,
            by: 'Maximiliane Oberhofer-Wintergerst',
            reason: 'The print service of the warehouse still needs it. It moves behind a private network in March, together with the scanners.',
        },
    ],
    picture: picture({
        ...longPicture,
        ports: [...open, { port: '9090', accepted: false }],
        more_ports: 5,
        groups: { sign_in: 'look', network: 'look', sites: 'look', data: 'look' },
    }),
};

export const securityPages = (server) =>
    Object.entries({
        fine: report(),
        'one-thing': report(
            {},
            {
                checks: checks({ 1: 'look' }),
                things: [password],
                picture: picture({ groups: { sign_in: 'look' } }),
            },
        ),
        two: report({}, two),
        many: report({ unread: 1 }, many),
        accepted: report(
            {},
            {
                checks: checks({ 4: 'accepted' }),
                accepted: [accepted],
                picture: picture({ ports: [{ port: '8080', accepted: true }], groups: { network: 'accepted' } }),
            },
        ),
        database: report(
            {},
            {
                checks: checks({ 10: 'does_not_apply', 11: 'does_not_apply', 12: 'does_not_apply' }),
                picture: picture({
                    web: false,
                    sites: [],
                    sites_total: 0,
                    programs: ['Ubuntu 26.04', 'PostgreSQL 18'],
                    groups: { sites: 'does_not_apply' },
                }),
            },
        ),
        old: report({ looked_at: ago(30), old: true, failed_at: ago(1) }),
        first: report({ looked_at: null, watched_since: null, looking: true }, null),
        'older-agent': report({ agent_needed: '0.15.0', looked_at: null }, null),
        member: report({ count: 2 }, null),
    }).map(([name, security]) => ({
        name: `server-security-${name}`,
        path: `/servers/${server}/security`,
        props: { security, security_count: security.count || null },
        open: openers[name],
    }));

const row = (group, state, title, text, at) => ({ group, state, title, fact: text ? { text, at } : null });
const card = (id, name, role, count, rows) => ({
    id,
    name,
    provider: 'digitalocean',
    role,
    sites: role === 'app' ? 3 : 0,
    supported: true,
    looked_at: ago(0.1),
    old: false,
    count,
    unread: 0,
    groups: Object.fromEntries(rows.map((one) => [one.group, one.state])),
    rows,
});
const fewServers = (app, database) => [
    card('a', app, 'app', 1, [
        row('sign_in', 'look', 'Password sign-in is on'),
        row('network', 'fine', null, '22, 80 and 443'),
        row('updates', 'fine', null, 'Last one', ago(6)),
        row('sites', 'fine', null, '3 sites, 3 users'),
        row('data', 'fine', null, 'Last one', ago(10)),
    ]),
    card('b', database, 'database', 0, [
        row('sign_in', 'fine', null, 'Passwords are off, also for root'),
        row('network', 'fine', null, '22, and 5432 for fra-app-1'),
        row('updates', 'fine', null, 'Last one', ago(6)),
        row('sites', 'does_not_apply'),
        row('data', 'accepted', null, 'Last one', ago(10)),
    ]),
];
const fleet = (servers) => ({ servers, things: [], agent_needed: '0.15.0' });

export const allSecurityPages = [
    { name: 'servers-security', path: '/servers/security' },
    ...Object.entries({
        few: fewServers('fra-app-1', 'fra-db-1'),
        'few-long': fewServers('acme-logistics-eu-central-production-app', 'acme-logistics-eu-central-production-db1'),
        one: fewServers('fra-app-1', '').slice(0, 1),
    }).map(([name, servers]) => ({
        name: `servers-security-${name}`,
        path: '/servers/security',
        props: { fleet: fleet(servers) },
    })),
];
