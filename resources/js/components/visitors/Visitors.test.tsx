// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { RemoveSite } from '@/components/RemoveSite';
import { siteDetail } from '@/lib/siteTesting';
import type { DatabaseCopy, ServerDetail, SiteDetail } from '@/types/models';
import type { ServerVisitors, SiteShowPageProps, VisitorAnswer } from '@/types/pages';

import { VisitorsCard } from './VisitorsCard';

type Sent = { onSuccess: () => void; onError: (errors: Record<string, string>) => void; onFinish: () => void };

type Asked = { only: string[]; onNetworkError: () => boolean; onFinish: () => void };

const put = vi.fn();
const remove = vi.fn();
const reload = vi.fn();
vi.mock('@inertiajs/react', async () => {
    const { useState } = await import('react');
    return {
        router: {
            put: (...args: unknown[]) => put(...args),
            reload: (options: Asked) => reload(options),
        },
        http: { getClient: () => ({}) },
        usePage: () => ({ props: {} }),
        useForm: (start: Record<string, unknown>) => {
            const [data, setData] = useState(start);
            const [errors, setErrors] = useState<Record<string, string>>({});
            let change = (all: Record<string, unknown>): unknown => all;
            return {
                data,
                errors,
                processing: false,
                setData: (key: string, value: unknown) => setData({ ...data, [key]: value }),
                reset: () => setData(start),
                clearErrors: () => setErrors({}),
                transform: (to: typeof change) => {
                    change = to;
                },
                delete: (url: string, options: Sent) =>
                    remove(url, change(data), {
                        fail: (found: Record<string, string>) => {
                            setErrors(found);
                            options.onError(found);
                        },
                    }),
            };
        },
        Link: 'a',
    };
});

let root: Root;
let roomy = true;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    roomy = true;
    vi.stubGlobal('matchMedia', () => ({
        matches: roomy,
        addEventListener: () => {},
        removeEventListener: () => {},
    }));
    put.mockClear();
    remove.mockClear();
    reload.mockReset();
    reload.mockImplementation(({ onFinish }) => onFinish());
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const show = (node: ReactNode) => act(() => root.render(node));
const text = () => document.body.textContent ?? '';
const button = (name: string, inside: ParentNode = document) =>
    [...inside.querySelectorAll('button')].filter((at) => at.textContent?.trim().startsWith(name)).at(-1);
const press = (name: string, inside?: ParentNode) => act(() => button(name, inside)?.click());
const dialog = () => [...document.querySelectorAll('dialog[open]')].at(-1) as HTMLDialogElement;
/** The answer of one question: the IP address is the first, a domain the second. */
const choose = (answer: string, question = 0, inside: ParentNode = document) =>
    act(() => inside.querySelectorAll<HTMLInputElement>(`input[value=${answer}]`)[question].click());
const type = (field: HTMLInputElement | HTMLTextAreaElement, value: string) =>
    act(() => {
        Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), 'value')?.set?.call(field, value);
        field.dispatchEvent(new Event('input', { bubbles: true }));
    });

const server = { id: 's1', name: 'web-1', ip_address: '203.0.113.10', ssh_user: 'sokmo', agent_version: '0.15.0' };
const answer = (over: Partial<VisitorAnswer> = {}): VisitorAnswer => ({
    answer: 'page',
    waiting: false,
    site: null,
    to: null,
    page: null,
    ...over,
});
const card = (over: Partial<ServerVisitors> = {}, manage = true, of = server) =>
    show(
        <VisitorsCard
            server={of as ServerDetail}
            manage={manage}
            visitors={{
                address: answer(),
                domain: answer(),
                sites: [{ id: 'a', name: 'shop', domain: 'shop.example.com' }],
                ...over,
            }}
        />,
    );

it('shows what visitors see and saves only the question that changed', () => {
    card();
    expect(text()).toContain('There is no site at this address');
    expect(text()).toContain('No site here yet');
    expect(text()).not.toContain('not saved');

    choose('send', 1);
    expect(text()).toContain('1 answer not saved');
    expect(text()).toContain('Seen after you save');
    // Without an address there is nothing to save.
    expect(button('Save')?.disabled).toBe(true);
    type(document.querySelector('input[inputmode=url]') as HTMLInputElement, 'https://www.example.com/hello');
    press('Save');
    const [url, data, options] = put.mock.calls[0] as [string, unknown, Sent];
    expect(url).toBe('/servers/s1/visitors');
    expect(data).toEqual({ domain: { answer: 'send', to: 'https://www.example.com/hello' } });

    act(() => options.onError({ 'domain.to': 'www.example.com leads nowhere yet.' }));
    expect(text()).toContain('leads nowhere yet');
    expect(text()).toContain('1 answer not saved');

    press('Discard');
    expect(text()).not.toContain('not saved');
    expect(text()).not.toContain('leads nowhere yet');
});

it.each([true, false])('keeps the other answer visible when a save would lose one (roomy %s)', (wide) => {
    roomy = wide;
    card({ domain: answer({ answer: 'unknown' }), refusal: 'Update Sokmo before changing what visitors see.' });
    expect(text()).toContain('Unknown');
    expect(text()).toContain('Update Sokmo');
    expect(text()).toContain(wide ? 'There is no site at this address' : 'Short page');
    expect(button('Save')).toBeUndefined();
});

it('says what a server does by itself while nobody has chosen', () => {
    card({ address: null, domain: null });
    expect(text()).toContain('Visitors are sent to https://');
    expect(text()).toContain('Nobody has chosen yet');
    expect(document.querySelectorAll('input:checked')).toHaveLength(0);
    expect(text()).not.toContain('not saved');
});

it('asks for a newer agent, and offers nothing that would not work', () => {
    card({ agent_needed: '0.15.0' }, true, { ...server, agent_version: '0.14.0' });
    expect(text()).toContain('This needs sokmo-agent 0.15.0');
    expect(text()).toContain('This server has 0.14.0');
    expect(document.querySelectorAll('input, button')).toHaveLength(0);
});

it('lets people look who cannot change it', () => {
    card({}, false);
    expect([...document.querySelectorAll('input')].every((input) => input.disabled)).toBe(true);
    expect(button('Edit page')).toBeUndefined();
});

it('says when the server does not have an answer yet', () => {
    card({ domain: answer({ waiting: true }) });
    expect(text().split('Seen in a few minutes')).toHaveLength(2);
    expect(text().split('Seen now')).toHaveLength(2);
});

it('saves an own page for both questions, and goes back to the standard one', () => {
    card();
    press('Edit page');
    expect(dialog().textContent).toContain('Show the same page at the IP address');
    expect(button('Back to the standard page', dialog())).toBeUndefined();
    type(dialog().querySelector('input[required]') as HTMLInputElement, 'We open soon');
    type(dialog().querySelector('textarea') as HTMLTextAreaElement, '<b>Soon</b>');
    // What the owner types is text, also in the picture of it.
    expect(dialog().querySelector('[role=img] b')).toBeNull();
    press('Save page', dialog());
    const own = { answer: 'page', title: 'We open soon', text: '<b>Soon</b>', logo: null };
    expect(put.mock.calls[0][1]).toEqual({ address: own, domain: own });

    press('Back to the standard page', dialog());
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')?.click());
    press('Save page', dialog());
    expect(put.mock.calls[1][1]).toEqual({ domain: { answer: 'page' } });
});

it('opens a sheet for each question on a phone', () => {
    roomy = false;
    card({ domain: answer({ answer: 'site', site: 'a' }) });
    expect(text()).toContain('Shows shop');
    expect(document.querySelectorAll('input')).toHaveLength(0);
    press('Somebody opens the IP address');
    choose('nothing', 0, dialog());
    press('Save', dialog());
    expect(put.mock.calls[0][1]).toEqual({ address: { answer: 'nothing' } });
});

const site = siteDetail({ id: 'x', server_id: 's1' });
const removal = (over: Partial<SiteDetail>, databaseCopy: DatabaseCopy | null = null) => {
    rerender(over, databaseCopy);
    press('Delete site');
};
type Host = Partial<NonNullable<SiteShowPageProps['database_host']>>;
const rerender = (over: Partial<SiteDetail>, databaseCopy: DatabaseCopy | null, host?: Host) =>
    show(
        <RemoveSite
            site={{ ...site, ...over }}
            database={host ? 'server' : databaseCopy ? 'local' : (undefined as never)}
            databaseHost={host as never}
            databaseCopy={databaseCopy}
            access={undefined as never}
            insteadSites={[{ id: 'b', name: 'blog', domain: 'blog.example.com' }]}
        />,
    );

it('asks what takes the place of the default site before it goes', () => {
    removal({ default_for: ['address', 'domain'] });
    expect(dialog().textContent).toContain('Step 1 of 3');
    press('Continue', dialog());
    expect(dialog().textContent).toContain('What do visitors without a site see instead?');
    choose('nothing', 0, dialog());
    press('Continue', dialog());
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    const [url, data, sent] = remove.mock.calls[0];
    expect(url).toBe('/sites/x');
    expect(data).toEqual({
        confirmation: 'shop',
        drop_database: false,
        forget: false,
        logins: [],
        instead: { answer: 'nothing' },
    });

    // What is wrong with the answer stands beside the answer.
    act(() => {
        sent.fail({ 'instead.answer': 'Choose what they see instead.' });
    });
    expect(dialog().textContent).toContain('Step 2 of 3');
    expect(dialog().textContent).toContain('Choose what they see instead.');
});

it('does not ask that for any other site', () => {
    removal({ default_for: [] });
    expect(dialog().textContent).toContain('Step 1 of 2');
    press('Continue', dialog());
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    expect(remove.mock.calls[0][1]).toEqual({ confirmation: 'shop', drop_database: false, forget: false, logins: [] });
});

it('shows the second database that goes along, and names the one that was seen', () => {
    const copy: DatabaseCopy = {
        made: [],
        name: 'shop_restored_1',
        unsure: false,
        backup_at: '2026-12-20T02:00:00Z',
        switched_at: null,
        bytes: 2048,
    };
    removal({ default_for: [] }, copy);
    expect(dialog().textContent).toContain('The database restored from the backup of');
    expect(dialog().textContent).toContain('Also delete both databases');
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')!.click());
    press('Continue', dialog());
    expect(dialog().textContent).toContain('its two databases are gone');

    // Somebody switches meanwhile. The request still names what the picture showed.
    const old = { ...copy, name: 'shop_before_1', switched_at: '2026-12-24T09:00:00Z' };
    rerender({ default_for: [] }, old);
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    const [, data, sent] = remove.mock.calls[0];
    expect(data).toEqual({
        confirmation: 'shop',
        drop_database: true,
        forget: false,
        logins: [],
        database_copy: 'shop_restored_1',
        database_copies: [],
    });

    // The panel refuses, and the picture of now comes back.
    act(() => {
        sent.fail({ drop_database: 'Look again at what goes with it.' });
    });
    expect(dialog().textContent).toContain('Step 1 of 2');
    expect(dialog().textContent).toContain('Look again at what goes with it.');
    expect(dialog().textContent).toContain('shop_before_1');
    expect(dialog().textContent).toContain('is only in the old database');
    press('Continue', dialog());
    press('Delete site', dialog());
    expect(remove.mock.calls[1][1]).toMatchObject({ database_copy: 'shop_before_1' });
});

it('names both databases that can be left when nobody knows which one the site uses', () => {
    const name = 'shop_restored_1 or shop_before_1';
    removal(
        { default_for: [] },
        { name, unsure: true, backup_at: '2026-12-20T02:00:00Z', switched_at: null, bytes: null, made: [] },
    );
    expect(dialog().textContent).toContain('A second database. Sokmo does not know which of these names it has');
    expect(dialog().textContent).toContain(name);
    expect(dialog().textContent).not.toContain('The database restored from');
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')!.click());
    press('Continue', dialog());
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    expect(remove.mock.calls[0][1]).toMatchObject({ drop_database: true, database_copy: name });
});

const withOthers = (
    others?: Partial<NonNullable<SiteShowPageProps['database_copies']>>,
    databaseCopy?: SiteShowPageProps['database_copy'],
) =>
    show(
        <RemoveSite
            site={site}
            database="local"
            databaseHost={undefined}
            databaseCopy={databaseCopy}
            otherCopies={others && { copies: null, known: null, both: false, too_many: false, ...others }}
            access={undefined as never}
        />,
    );
const orphan = { name: 'shop_before_20261226_101500', job: 'job-1', bytes: 2048 };
const restored: DatabaseCopy = {
    name: 'shop_restored_1',
    unsure: false,
    backup_at: '2026-12-20T02:00:00Z',
    switched_at: null,
    bytes: 2048,
    made: [{ name: 'shop_restored_1', job: 'job-a' }],
};

/** Opens the dialog, hears the answer of the server, and goes to the end with the databases. */
const deleteAll = () => {
    press('Delete site');
    act(() => {
        reload.mock.calls[0]?.[0].onFinish();
    });
    const picture = dialog().textContent;
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')!.click());
    press('Continue', dialog());
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    return { picture, sent: remove.mock.calls[0][1] };
};

it('shows the size of now, and sends the job of the copy that the panel remembers', () => {
    withOthers({ copies: [orphan], known: { bytes: 10_000_000_000 } }, restored);
    const { picture, sent } = deleteAll();
    expect(picture).toContain('The database restored from the backup of');
    expect(picture).toMatch(/10\sGB/);
    expect(picture).not.toMatch(/2\sKB/);
    expect(picture).toContain('Also delete all 3 databases');
    expect(sent.database_copies).toEqual([...restored.made, { name: orphan.name, job: 'job-1' }]);
});

it('does not describe another copy as the one that had its name', () => {
    withOthers({ copies: [{ name: restored.name, job: 'job-b', bytes: 4096 }] }, restored);
    const { picture, sent } = deleteAll();
    expect(picture).not.toContain('The database restored from the backup of');
    expect(picture).toContain('Another copy, which has this name now');
    expect(sent).toMatchObject({
        database_copy: restored.name,
        database_copies: [{ name: restored.name, job: 'job-b' }],
    });
});

it('still names the copy that the panel remembers when the server says nothing', () => {
    withOthers({ copies: null }, restored);
    const { picture, sent } = deleteAll();
    expect(picture).toContain('The database restored from the backup of');
    expect(sent.database_copies).toEqual(restored.made);
});

it('asks the server which copies there are, and waits for the answer before they can go', () => {
    vi.useFakeTimers();
    let answered = () => {};
    reload.mockImplementation(({ onFinish }) => {
        answered = onFinish;
    });
    withOthers(undefined);
    expect(reload).not.toHaveBeenCalled();
    press('Delete site');
    expect(reload.mock.calls[0][0].only).toEqual(['database_copies']);
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')!.click());
    expect(dialog().querySelector('button[type=submit]')!.getAttribute('aria-busy')).toBe('true');
    act(() => void vi.advanceTimersByTime(400));
    // Why it waits, for the eye too.
    const says = [...dialog().querySelectorAll('[role=status]')].find(
        (one) => one.textContent === 'Looking for copies',
    )!;
    expect(says.closest('.sr-only')).toBeNull();
    act(() => dialog().querySelector('form')!.requestSubmit());
    expect(dialog().textContent).toContain('Step 1 of 2');

    withOthers({ copies: [orphan, { name: 'shop_restored_20261226_101500', job: 'job-2', bytes: null }] });
    act(() => answered());
    act(() => void vi.advanceTimersByTime(600));
    vi.useRealTimers();
    expect(dialog().textContent).not.toContain('Looking for copies');
    expect(dialog().textContent).toContain(orphan.name);
    expect(dialog().textContent).toContain('Also delete all 3 databases');
    press('Continue', dialog());
    expect(dialog().textContent).toContain('its 3 databases are gone');
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    const [, data, sent] = remove.mock.calls[0];
    expect(data.database_copies).toEqual([
        { name: orphan.name, job: 'job-1' },
        { name: 'shop_restored_20261226_101500', job: 'job-2' },
    ]);

    // What goes with it changed, so the server is asked again.
    act(() => {
        sent.fail({ drop_database: 'Look again at what goes with it.' });
    });
    expect(dialog().textContent).toContain('Step 1 of 2');
    expect(reload).toHaveBeenCalledTimes(2);
});

it('names both databases of an unclear switch on their own when both are there', () => {
    const name = 'shop_restored_1 or shop_before_1';
    const names = name.split(' or ');
    const made = names.map((name, at) => ({ name, job: `job-${at}` }));
    withOthers(
        { copies: made.map((copy) => ({ ...copy, bytes: 2048 })), both: true },
        { name, unsure: true, backup_at: '2026-12-20T02:00:00Z', switched_at: null, bytes: null, made },
    );
    press('Delete site');
    act(() => {
        reload.mock.calls[0]?.[0].onFinish();
    });
    expect(dialog().textContent).not.toContain(name);
    for (const one of names) expect(dialog().textContent).toContain(one);
    expect(dialog().textContent).toContain('a restore whose switch did not finish clearly');
    expect(dialog().textContent).toContain('Also delete all 3 databases');
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')!.click());
    press('Continue', dialog());
    expect(dialog().textContent).toContain('its 3 databases are gone');
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    expect(remove.mock.calls[0][1]).toMatchObject({ database_copy: name, database_copies: made });
});

it('does not offer to delete more copies than one removal takes', () => {
    withOthers({ too_many: true });
    press('Delete site');
    act(() => {
        reload.mock.calls[0]?.[0].onFinish();
    });
    expect(dialog().querySelector('input[type=checkbox]')).toBeNull();
    expect(dialog().textContent).toContain('more than 1,000 copies on web-1');
    press('Continue', dialog());
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    expect(remove.mock.calls[0][1]).toMatchObject({ drop_database: false });
});

it('says that nobody heard an answer when the connection is lost, and forgets the one from before', () => {
    withOthers({ copies: [orphan] });
    reload.mockImplementation(({ onNetworkError, onFinish }) => {
        expect(onNetworkError()).toBe(false);
        onFinish();
    });
    press('Delete site');
    expect(dialog().textContent).not.toContain(orphan.name);
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')!.click());
    expect(dialog().textContent).toContain('did not say whether earlier restores left other copies');
});

it('says when the server did not name its copies, and names none by itself', () => {
    withOthers({ copies: null });
    press('Delete site');
    expect(dialog().textContent).not.toContain('did not say');
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')!.click());
    expect(dialog().textContent).toContain('web-1 did not say whether earlier restores left other copies');
    press('Continue', dialog());
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    // The server stops the removal when it has one.
    expect(remove.mock.calls[0][1].database_copies).toEqual([]);
});

it('sends what the picture said about the files, and begins again when that changed', () => {
    removal({ server_unreachable: true });
    expect(dialog().textContent).toContain('The site and its files, if the server still runs');
    press('Continue', dialog());

    // The server answers again meanwhile. The request still says what the person read.
    rerender({ server_unreachable: false, default_for: ['address'] }, null);
    expect(dialog().textContent).toContain('Step 2 of 2');
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    const [, data, sent] = remove.mock.calls[0];
    expect(data).toEqual({ confirmation: 'shop', drop_database: false, forget: true, logins: [] });

    act(() => {
        sent.fail({ forget: 'web-1 answers again, so this would delete the files too.' });
    });
    expect(dialog().textContent).toContain('Step 1 of 3');
    expect(dialog().textContent).toContain('web-1 answers again, so this would delete the files too.');
    expect(dialog().textContent).toContain('Deleted for good');
    press('Continue', dialog());
    choose('nothing', 0, dialog());
    press('Continue', dialog());
    expect(dialog().querySelector('input')?.value).toBe('');
});

it('does not take the choice about the database along to a server that stopped answering', () => {
    const copy: DatabaseCopy = {
        made: [],
        name: 'shop_restored_1',
        unsure: false,
        backup_at: '2026-12-20T02:00:00Z',
        switched_at: null,
        bytes: 1,
    };
    removal({}, copy);
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')!.click());
    press('Continue', dialog());
    rerender({ server_unreachable: true }, copy);
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    expect(remove.mock.calls[0][1]).toMatchObject({ drop_database: true, forget: false });
    act(() => {
        remove.mock.calls[0][2].fail({ forget: 'web-1 does not answer now, so the files would stay there.' });
    });
    expect(dialog().textContent).toContain('Sokmo forgets');
    press('Continue', dialog());
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    expect(remove.mock.calls[1][1]).toEqual({ confirmation: 'shop', drop_database: false, forget: true, logins: [] });
});

it('sends the login that the picture named, and begins again when another one closes', () => {
    const gone = { server_unreachable: true, domain: 'shop.example.com' };
    rerender(gone, null, { name: 'db-1', unreachable: true });
    press('Delete site');
    // A silent server closes it later.
    expect(dialog().textContent).toContain('Its database login on db-1. If the site still runs, it stops working.');
    press('Continue', dialog());
    rerender(gone, null, { name: 'db-2', unreachable: false });
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    const login = { site: 'x', domain: 'shop.example.com', server: 'db-1' };
    expect(remove.mock.calls[0][1]).toEqual({
        confirmation: 'shop',
        drop_database: false,
        forget: true,
        logins: [login],
    });
    const reason = 'This would also close the database login of shop.example.com on db-2.';
    act(() => {
        remove.mock.calls[0][2].fail({ logins: reason });
    });
    expect(dialog().textContent).toContain(reason);
    expect(dialog().textContent).toContain('Its database login on db-2. If the site still runs, it stops working.');
    press('Continue', dialog());
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    expect(remove.mock.calls[1][1]).toMatchObject({ forget: true, logins: [{ ...login, server: 'db-2' }] });
});

it('lets go of the database when its server stops answering', () => {
    const copy: DatabaseCopy = {
        made: [],
        name: 'shop_restored_1',
        unsure: false,
        backup_at: '2026-12-20T02:00:00Z',
        switched_at: null,
        bytes: 1,
    };
    removal({}, copy);
    act(() => dialog().querySelector<HTMLInputElement>('input[type=checkbox]')!.click());
    press('Continue', dialog());
    rerender({}, copy, { name: 'db-1', unreachable: true });
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    expect(remove.mock.calls[0][1]).toMatchObject({ drop_database: true });
    act(() => {
        remove.mock.calls[0][2].fail({ drop_database: 'db-1 does not answer, so Sokmo cannot delete the database.' });
    });
    expect(dialog().textContent).toContain('Its database on db-1, which does not answer now');
    expect(dialog().textContent).not.toContain('Its database and database user');
    press('Continue', dialog());
    expect(dialog().textContent).toContain('The site is gone after this.');
    press('Delete site', dialog());
    expect(remove.mock.calls[1][1]).toMatchObject({ confirmation: 'shop', drop_database: false, forget: false });
});

it('says when the login closes while the server of the site answers', () => {
    const site = { domain: 'shop.example.com' };
    rerender(site, null, { name: 'db-1', unreachable: false });
    press('Delete site');
    expect(dialog().textContent).toContain('Its database on db-1, with its login switched off');
    rerender(site, null, { name: 'db-1', unreachable: true });
    expect(dialog().textContent).toContain(
        'Its database on db-1, which does not answer now. Sokmo closes its login when it does',
    );
    press('Continue', dialog());
    type(dialog().querySelector('input') as HTMLInputElement, 'shop');
    press('Delete site', dialog());
    expect(remove.mock.calls[0][1]).toMatchObject({
        forget: false,
        logins: [{ site: 'x', domain: 'shop.example.com', server: 'db-1' }],
    });
});
