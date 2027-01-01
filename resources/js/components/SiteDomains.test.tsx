import { renderToStaticMarkup as render } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import type { CertificateReason, DnsFacts, DomainCheck, SiteDetail, SiteDomains } from '@/types/models';

import { CertificateTimes } from './CertificateReason';
import { domainLook, MakeMain, notMain, SiteDomainsCard } from './SiteDomains';
import { BuildOfBranch, SiteRunsCard } from './SiteRuns';

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: {},
    usePage: () => ({ url: '/sites/one', props: {} }),
    useForm: (data: object) => ({ data, errors: {} }),
}));

const site = siteDetail({ id: 'one' });
const plain: SiteDomains = { others: [], app_url: 'main', needs_agent: false };
const change: NonNullable<SiteDomains['change']> = {
    from: 'shop.example.com',
    to: 'shop.example.org',
    state: 'running',
    undo: false,
    can_undo: false,
    app_url: true,
    at: new Date().toISOString(),
};
const card = (domains: SiteDomains, canManage = true, at = site) =>
    render(<SiteDomainsCard site={at} domains={domains} canManage={canManage} />);

it('shows a small site its one domain and nothing extra', () => {
    const html = card(plain);
    expect(html).toContain('shop.example.com');
    expect(html).toContain('Add domain');
    for (const extra of ['Make main', 'Undo', 'More actions', 'Redirects']) expect(html).not.toContain(extra);
});

it('says what each other domain does', () => {
    const html = card({
        ...plain,
        others: [
            { name: 'old.example.com', role: 'redirect' },
            { name: 'shop.example.net', role: 'serve' },
        ],
    });
    expect(html).toContain('Redirects to the main domain');
    expect(html).toContain('Shows the same site');
    expect(html).toContain('More actions for old.example.com');
});

it('gives people who cannot change it only the list', () => {
    const html = card({ ...plain, others: [{ name: 'old.example.com', role: 'redirect' }] }, false);
    expect(html).toContain('old.example.com');
    for (const control of ['Add domain', 'Check again', 'More actions', 'Checking'])
        expect(html).not.toContain(control);
    expect(render(<SiteRunsCard site={site} canManage={false} />)).not.toContain('Change');
});

it('tells how the change of the main domain goes, and offers to take it back', () => {
    expect(card({ ...plain, change })).toContain('stays the main domain until');

    const error = 'shop.example.org/up answered HTTP 503.';
    expect(card({ ...plain, change: { ...change, state: 'failed', error } })).toContain(error);
    const old = new Date(Date.now() - 2 * 24 * 60 * 60_000).toISOString();
    expect(card({ ...plain, change: { ...change, state: 'failed', error, at: old } })).not.toContain(error);

    const done = { ...change, state: 'done' as const, can_undo: true };
    const moved = { ...site, domain: 'shop.example.org' };
    expect(card({ ...plain, change: done }, true, moved)).toContain('Undo');
    expect(card({ ...plain, change: done }, false, moved)).not.toContain('Undo');
});

it('keeps the current domain and waits when the change is unknown', () => {
    const html = card({ ...plain, change: { ...change, state: 'unknown' } });
    expect(html).toContain('Unknown');
    expect(html).toContain('Update Sokmo to see how the domain change went.');
    expect(html).toContain(site.domain);
    expect(html).not.toContain('Changing the main domain');
    expect(html).not.toContain('Undo');
    expect(html).toMatch(/<button[^>]*disabled[^>]*>[^]*?Add domain/);
});

it('lets the old domain show the site when browsers remember that it was the target', () => {
    const www = 'www.shop.example.com';
    const twin = { ...site, www_redirect: true, www_redirect_from: www };
    const dialog = (at: SiteDetail, to: string) => {
        const html = render(<MakeMain site={at} domains={plain} to={to} refused={false} close={() => {}} />);
        const inputs = html.match(/<input[^>]*>/g) ?? [];
        return {
            role: inputs
                .find((input) => input.includes('radio') && input.includes('checked=""'))
                ?.match(/value="(\w+)"/)?.[1],
            appUrl: inputs.some((input) => input.includes('checkbox') && input.includes('checked=""')),
            says: html.includes('go round in'),
        };
    };
    // The app would refuse shop.example.com with the www address in APP_URL. PHP takes every name.
    expect(dialog(twin, www)).toEqual({ role: 'serve', appUrl: false, says: true });
    expect(dialog({ ...twin, runtime: 'php' }, www)).toEqual({ role: 'serve', appUrl: true, says: true });
    const bare = { ...site, domain: www, www_redirect: true, www_redirect_from: site.domain };
    expect(dialog(bare, site.domain)).toEqual({ role: 'serve', appUrl: true, says: true });
    // It may have been a redirect before somebody let it show the site.
    expect(dialog(site, www)).toEqual({ role: 'serve', appUrl: false, says: true });
    expect(dialog({ ...site, domain: www }, site.domain)).toEqual({ role: 'serve', appUrl: true, says: true });
    // No browser kept this one.
    expect(dialog(twin, 'shop.example.org')).toEqual({ role: 'redirect', appUrl: true, says: false });
});

it('has words for every state, and calls only a working domain live', () => {
    const states: Array<DomainCheck['state']> = [
        'waiting',
        'elsewhere',
        'proxied',
        'circles',
        'certificate',
        'refused',
        'live',
        'unknown',
    ];
    const dns: DnsFacts = {
        name: 'a.example.com',
        addresses: ['198.51.100.7'],
        records: [{ record_type: 'A', value: '203.0.113.8', optional: false, found: false }],
        wrong: [{ record_type: 'A', address: '198.51.100.7' }],
        advice: 'The A record points to 198.51.100.7. Change it to 203.0.113.8.',
    };
    const looks = states.map((state) =>
        domainLook({
            state,
            ...dns,
        }),
    );
    expect(new Set(looks.map(({ label }) => label)).size).toBe(states.length);
    states.forEach((state, index) => {
        const works = state === 'live' || state === 'proxied';
        expect(looks[index].tone === 'ok').toBe(works);
        expect(Boolean(looks[index].help)).toBe(!works);
    });
    expect(looks[1].help).toMatch(/198\.51\.100\.7.*proxy/);

    // With one right record beside it, no proxy is in the way.
    const mixed = domainLook({ ...dns, state: 'elsewhere', addresses: ['203.0.113.8', '198.51.100.7'] });
    expect(mixed).toMatchObject({ label: 'Also leads somewhere else', help: dns.advice });
});

it('says why a certificate does not come, and quotes only what it does not know', () => {
    const facts = { name: 'a.example.com', addresses: [], records: [], wrong: [], advice: null };
    const why = (certificate: DomainCheck['certificate']) =>
        domainLook({ ...facts, state: 'certificate', certificate });
    const reason = {
        waits: false,
        expired: false,
        text: 'Open the port.',
        said: null,
        until: null,
        tried: null,
        next: null,
    };

    expect(why(reason)).toEqual({ tone: 'warn', label: 'No certificate yet', help: 'Open the port.' });
    expect(why({ ...reason, waits: true })).toMatchObject({ tone: 'info', label: 'Certificate on its way' });
    expect(why({ ...reason, expired: true })).toMatchObject({ tone: 'warn', label: 'Certificate expired' });
    expect(why({ ...reason, text: 'It says:', said: 'no <b>' }).help).toBe('It says: “no <b>”');
    // An older agent does not know why.
    expect(why(null)).toEqual(why(undefined));
    expect(why(null).help).toContain('usually takes a minute');
    // Cloudflare says it as well, and nothing comes by itself while it stands in between.
    const behind = domainLook({ ...facts, state: 'certificate', behind: 'cloudflare' });
    expect(behind).toMatchObject({ tone: 'warn', label: 'No certificate yet' });
    expect(behind.help).toContain('“DNS only”');
});

it('shows when the server asks again, and until when nobody gives a certificate', () => {
    const at = (minutes: number) => new Date(Date.now() + minutes * 60_000).toISOString();
    const reason = { waits: false, expired: false, text: '', said: null, until: null, tried: null, next: null };
    const times = (more: Partial<CertificateReason>) =>
        render(<CertificateTimes reason={{ ...reason, ...more }} />).replace(/<[^>]*>/g, ' ');

    expect(times({})).toBe('');
    expect(times({ tried: at(-5), next: at(10) })).toMatch(/Last try\s+5.min.*Next try\s+in 10.min/);
    expect(times({ next: at(300), waits: true })).toMatch(/Asks at the latest\s+in 5.h/);
    const limit = times({ tried: at(-5), next: at(10), until: at(3 * 24 * 60) });
    expect(limit).toContain('Possible again');
    expect(limit).not.toContain('Next try');
    // What is over says nothing.
    expect(times({ next: at(-1), until: at(-1) })).toBe('');
});

it('names the setting at Cloudflare that sends visitors in circles', () => {
    const facts = { name: 'a.example.com', addresses: [], records: [], wrong: [], advice: null };
    const circles = domainLook({ ...facts, state: 'circles', behind: 'cloudflare' });
    expect(circles).toMatchObject({ tone: 'warn', label: 'Goes in circles' });
    expect(circles.help).toContain('likely');
    expect(circles.help).toContain('Set the encryption mode there to “Full (strict)”.');
    // A rule at Cloudflare looks the same from outside.
    expect(circles.help).toContain('If it is set already, look for a redirect rule there.');
    expect(notMain({ ...facts, state: 'circles', behind: 'cloudflare' })).toBeDefined();
    // Another reason, and another state, say nothing about it.
    for (const state of ['elsewhere', 'live', 'refused', 'certificate', 'unknown'] as const)
        expect(domainLook({ ...facts, state }).help ?? '').not.toContain('encryption mode');
});

it('keeps a domain from the lead while Cloudflare hides where it goes', () => {
    const facts = { name: 'a.example.com', addresses: [], records: [], wrong: [], advice: null };
    expect(notMain({ ...facts, state: 'proxied', behind: 'cloudflare', hidden: true })).toContain('DNS only');
    expect(notMain({ ...facts, state: 'refused', behind: 'cloudflare', hidden: true })).toContain('DNS only');
    const refused = domainLook({ ...facts, state: 'refused', behind: 'cloudflare', hidden: true });
    expect(refused.help).toContain('DNS only');
    expect(refused.help).not.toContain('It leads here');
    expect(notMain({ ...facts, state: 'proxied', behind: 'other', hidden: false })).toBeUndefined();
    expect(notMain({ ...facts, state: 'live' })).toBeUndefined();
    expect(notMain(undefined)).toContain('as soon as');
});

it('says what the next push to another branch does', () => {
    const build = (answer?: Parameters<typeof BuildOfBranch>[0]['build']) =>
        render(<BuildOfBranch site={site} branch="staging" build={answer} />);
    expect(build({ workflow: true, file: 'sokmo.yml', builds_branch: true })).toContain('and deployed');
    expect(build({ workflow: true, file: 'sokmo.yml', builds_branch: false })).toContain('branches: [main, staging]');
    const none = { workflow: false, file: null, builds_branch: null };
    expect(build({ ...none, build_file: 'name: x' })).toMatch(
        /has no build workflow.*?Copy the file.*?\/new\/staging\?filename=[^"]*value=name%3A\+x"/s,
    );
    // Without a file that fits, there is no button that would copy nothing.
    expect(build(none)).not.toContain('Copy the file');
    for (const unsure of [undefined, { workflow: true, file: 'sokmo.yml', builds_branch: null }])
        expect(build(unsure)).toContain('could not see');
});
