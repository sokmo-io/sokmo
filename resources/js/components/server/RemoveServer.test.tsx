// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { ServerDetail, SiteUnit } from '@/types/models';
import type { LoginElsewhere } from '@/types/pages';

import { RemoveServerButton } from './RemoveServer';

const remove = vi.fn();
vi.mock('@inertiajs/react', async () => {
    const { useRef, useState } = await import('react');
    type Errors = Record<string, string>;
    return {
        usePage: () => ({ props: { errors: {} } }),
        useForm: (start: Record<string, string>) => {
            const [data, setData] = useState(start);
            const [errors, setErrors] = useState<Errors>({});
            const change = useRef((data: Record<string, string>): unknown => data);
            return {
                data,
                errors,
                processing: false,
                setData: (key: string, value: string) => setData({ ...data, [key]: value }),
                reset: () => setData(start),
                clearErrors: () => setErrors({}),
                transform: (by: typeof change.current) => (change.current = by),
                delete: (url: string, { onError }: { onError?: (errors: Errors) => void } = {}) =>
                    remove(url, change.current(data), (errors: Errors) => {
                        setErrors(errors);
                        onError?.(errors);
                    }),
            };
        },
        Link: 'a',
    };
});

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    remove.mockClear();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const server = (over: Partial<ServerDetail> = {}) =>
    ({ id: 's1', name: 'web-1', status: 'ready', provider: 'hetzner', role: 'app', ...over }) as ServerDetail;
const show = (value: ServerDetail, sites: SiteUnit[] = [], logins: LoginElsewhere[] = []) =>
    act(() => root.render(<RemoveServerButton server={value} sites={sites} logins={logins} disabled={false} />));
const open = (...page: Parameters<typeof show>) => {
    show(...page);
    press('Remove server');
};
const dialog = () => document.querySelector('dialog') as HTMLDialogElement;
const button = (name: string, inside: ParentNode = document) =>
    [...inside.querySelectorAll('button')].find((at) => at.textContent?.trim().startsWith(name));
const press = (name: string, inside?: ParentNode) => act(() => button(name, inside)?.click());
const type = (value: string) =>
    act(() => {
        const input = dialog().querySelector('input') as HTMLInputElement;
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });

it('shows what goes and what stays, then asks for the name', () => {
    open(server());
    expect(dialog().textContent).toContain('Sokmo forgets');
    expect(dialog().textContent).toContain('The server keeps running');
    expect(dialog().querySelector('input')).toBeNull();
    press('Continue', dialog());
    expect(remove).not.toHaveBeenCalled();
    expect(button('Remove server', dialog())?.disabled).toBe(true);
    type('web-2');
    expect(button('Remove server', dialog())?.disabled).toBe(true);
    type('web-1');
    press('Remove server', dialog());
    expect(remove.mock.calls[0].slice(0, 2)).toEqual(['/servers/s1', { confirmation: 'web-1', logins: [] }]);
});

it('begins again at the picture', () => {
    open(server());
    press('Continue', dialog());
    type('web-1');
    press('Back', dialog());
    expect(dialog().textContent).toContain('Sokmo forgets');
    press('Cancel', dialog());
    press('Remove server');
    press('Continue', dialog());
    expect(dialog().querySelector('input')?.value).toBe('');
});

it('names the sites that go with a server that is silent', () => {
    const sites = ['a.test', 'b.test', 'c.test', 'd.test'].map((domain) => ({ id: domain, domain }) as SiteUnit);
    open(server({ unreachable_since: '2026-12-23T01:00:00Z' }), sites);
    expect(dialog().textContent).toContain('4 sites with all history');
    expect(dialog().textContent).toContain('a.test, b.test, c.test and 1 other');
    expect(dialog().textContent).toContain('The machine is left as it is');
});

const silent = server({ unreachable_since: '2026-12-23T01:00:00Z' });
const unit = (domain: string, status: SiteUnit['status'] = 'down') => ({ id: domain, domain, status }) as SiteUnit;

it('says that a site stops when its database is on another server', () => {
    open(silent, [unit('shop.test')], [{ site: 's1', domain: 'shop.test', server: 'db-1' }]);
    expect(dialog().textContent).toContain(
        'The database login of shop.test on db-1. If the site still runs, it stops working.',
    );
    expect(dialog().textContent).toContain('All files and databases on it stay');
    expect(dialog().textContent).not.toContain('Everything on it stays');
    expect(dialog().textContent).not.toContain('still answer');
});

it('names every one of many logins, and says first that sites still answer', () => {
    const domains = Array.from({ length: 15 }, (_, at) => `s${at + 10}.test`);
    const sites = domains.map((domain, at) => unit(domain, at < 2 ? 'up' : 'down'));
    open(
        silent,
        sites,
        domains.map((domain, at) => ({ site: domain, domain, server: at === 14 ? 'db-2' : 'db-1' })),
    );
    const words = dialog().textContent ?? '';
    expect(words).toContain('The database logins of 15 sites. If the sites still run, they stop working.');
    const listed = [...dialog().querySelectorAll('ul[aria-label="Database logins"] li')].map((row) => row.textContent);
    expect(listed).toEqual(domains.map((domain, at) => `${domain} on ${at === 14 ? 'db-2' : 'db-1'}`));
    const first = words.indexOf('2 of its sites still answer. The server probably runs, and only SSH is blocked.');
    expect(first).toBeGreaterThan(-1);
    expect(first).toBeLessThan(words.indexOf('Sokmo forgets'));
});

it('sends the logins that the picture named, and begins again when there are more', () => {
    open(silent, [unit('shop.test')]);
    press('Continue', dialog());
    // The database server answers again meanwhile. The request still says what the person read.
    const login = { site: 's1', domain: 'shop.test', server: 'db-1' };
    show(silent, [unit('shop.test')], [login]);
    type('web-1');
    press('Remove server', dialog());
    expect(remove.mock.calls[0][1]).toEqual({ confirmation: 'web-1', logins: [] });
    const reason = 'This would also close the database login of shop.test on db-1.';
    act(() => {
        remove.mock.calls[0][2]({ logins: reason });
    });
    expect(dialog().textContent).toContain(reason);
    expect(dialog().textContent).toContain('The database login of shop.test on db-1.');
    press('Continue', dialog());
    expect(dialog().querySelector('input')?.value).toBe('');
    type('web-1');
    press('Remove server', dialog());
    expect(remove.mock.calls[1][1]).toEqual({ confirmation: 'web-1', logins: [login] });
});

it('changes nothing for a silent server whose sites keep their data at home', () => {
    open(silent, [unit('a.test', 'up')]);
    expect(dialog().textContent).toContain('Everything on it stays, also its sites and databases');
    expect(dialog().textContent).not.toContain('login');
    expect(dialog().textContent).not.toContain('still answers');
});

it('asks once for a draft that nothing is connected to', () => {
    open(server({ status: 'waiting' }));
    expect(dialog().textContent).toContain('No machine is changed');
    press('Remove server', dialog());
    expect(remove).toHaveBeenCalledTimes(1);
});

it('confirms only the installations shown before typing the server name', () => {
    const installations = ['/home/merchant/shop'];
    open(server({ installations }));
    expect(dialog().textContent).toContain('may have left files, services and databases');
    expect(dialog().textContent).toContain(installations[0]);
    press('Continue', dialog());
    show(server({ installations: [...installations, '/home/writer/blog'] }));
    type('web-1');
    press('Remove server', dialog());
    expect(remove.mock.calls[0][1]).toEqual({ confirmation: 'web-1', logins: [], installations });
    act(() => {
        remove.mock.calls[0][2]({ installations: 'Check the list again.' });
    });
    expect(dialog().textContent).toContain('/home/writer/blog');
    expect(dialog().querySelector('input')).toBeNull();
});
