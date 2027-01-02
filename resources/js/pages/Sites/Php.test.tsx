// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import { clearToasts, getToasts } from '@/lib/toasts';
import type { PhpUsed, PhpValues, SitePhp } from '@/types/models';

import { PhpPanel } from './Php';

const put = vi.hoisted(() => vi.fn());
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    router: { put },
    usePage: () => ({ url: '/sites/shop/php', props: {} }),
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    put.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    clearToasts();
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const site = siteDetail({ runtime: 'php' });
const php: SitePhp = { version: '8.4', state: 'supported', choices: [] };
const values: PhpValues = {
    chosen: {},
    usual: { memory: 128, processes: 16, start: 'ready', upload: 64, seconds: 30, fields: 1000 },
    limits: {
        memory: [32, 2048],
        processes: [1, 64],
        upload: [1, 2048],
        seconds: [5, 3600],
        fields: [100, 100_000],
        max_memory: [32, 4096],
        job_memory: [128, 4096],
    },
    commands: ['exec', 'proc_open'],
    more: [
        {
            ini: 'max_file_uploads',
            name: 'Files in one upload',
            about: 'PHP drops the files above this number.',
            unit: '',
            switch: false,
            least: 1,
            most: 500,
            step: 10,
            usual: 20,
            from_off: null,
        },
        {
            ini: 'allow_url_fopen',
            name: 'Open web addresses like files',
            about: 'Some older packages need it.',
            unit: '',
            switch: true,
            least: 0,
            most: 1,
            step: 1,
            usual: 1,
            from_off: null,
        },
    ],
    memory: { total: 3891, kept: 1152, database: true },
    neighbours: 2,
};
const dirty = vi.fn();
const show = (more: Partial<PhpValues> = {}, canManage = true, at = php) =>
    act(() =>
        root.render(
            <PhpPanel site={site} php={at} values={{ ...values, ...more }} canManage={canManage} onDirty={dirty} />,
        ),
    );
const text = () => (document.body.textContent ?? '').replaceAll('\u00A0', ' ');
const button = (name: string) =>
    [...document.querySelectorAll('button')].find((one) =>
        (one.getAttribute('aria-label') ?? one.textContent ?? '').startsWith(name),
    );
const press = (name: string) => act(() => button(name)!.click());

it('keeps an unfamiliar change locked without claiming it worked or offering removal', () => {
    const change = {
        from: '8.4',
        to: '8.5',
        state: 'unknown',
        settings: false,
        log: [],
        error: null,
        started_at: '2026-12-24T09:00:00Z',
        finished_at: null,
        leftover: { state: 'offered', error: null },
    } satisfies NonNullable<SitePhp['change']>;
    show({}, true, { ...php, change });
    expect(text()).toContain('Unknown');
    expect(button('Change version')?.disabled).toBe(true);
    expect(text()).not.toContain('all run it');
    expect(button('Remove PHP')).toBeUndefined();
    show();
    expect(text()).not.toContain('Unknown');
    expect(button('Change version')?.disabled).toBe(false);
    expect(getToasts()).toHaveLength(0);
});

it('reports the last PHP change when another one started between polls', () => {
    const change = {
        from: '8.4',
        to: '8.4',
        state: 'running',
        settings: true,
        log: [],
        error: null,
        started_at: '2026-12-24T09:00:00Z',
        finished_at: null,
    } satisfies NonNullable<SitePhp['change']>;
    show({}, true, { ...php, change });
    show({}, true, {
        ...php,
        change: {
            ...change,
            settings: false,
            started_at: '2026-12-24T09:01:00Z',
            extensions: { added: ['imagick'], removed: [] },
        },
    });
    expect(getToasts()).toHaveLength(0);
    show();
    expect(getToasts().map((item) => item.message)).toEqual(['shop has imagick']);
});

it('says nothing about saving until a value differs', () => {
    show();
    expect(text()).toContain('Fits, also when all are busy');
    expect(button('Review and save')).toBeUndefined();
    press('More: Time');
    expect(text()).toContain('1 value not saved');
    expect(dirty).toHaveBeenLastCalledWith(true);
    press('Undo');
    expect(button('Review and save')).toBeUndefined();
    expect(dirty).toHaveBeenLastCalledWith(false);
});

it('suggests a number of processes when it is too much, and sends only what was chosen', () => {
    show();
    press('More: Memory');
    press('More: Memory');
    expect(text()).toContain('333 MB too much for web-1.');
    press('Use 14');
    expect(text()).not.toContain('too much for');
    press('Review and save');
    expect(text()).toContain('Visitors get them only when /up answers.');
    press('Check and save');
    expect(put).toHaveBeenCalledTimes(1);
    expect(put.mock.calls[0]!.slice(0, 2)).toEqual(['/sites/shop/php-settings', { memory: 192, processes: 14 }]);
    const options = put.mock.calls[0]![2];
    act(() => void options.onError({ settings: 'web-1 is busy with a backup. Try again when it is done.' }));
    expect(text()).toContain('web-1 is busy with a backup.');
});

it('brings back the old values and the defaults', () => {
    show({ chosen: { memory: 256 }, before: { settings: { seconds: 60 }, actor: 'Sam', at: null } });
    press('Bring back');
    press('Review and save');
    press('Check and save');
    expect(put.mock.calls[0]![1]).toEqual({ seconds: 60 });
    act(() => root.render(null));
    show({ chosen: { memory: 256 } });
    press('All back to default');
    press('Review and save');
    press('Check and save');
    expect(put.mock.calls[1]![1]).toEqual({});
});

it('changes nothing for people who may not, or while something else runs', () => {
    const locked = () => document.querySelector('fieldset')!.disabled;
    show({}, false);
    expect(locked()).toBe(true);
    show({ problem: 'Changing PHP settings needs sokmo-agent 0.15.0 or later, and web-1 runs 0.14.0.' });
    expect(locked()).toBe(true);
    expect(text()).toContain('needs sokmo-agent 0.15.0');
    show();
    expect(locked()).toBe(false);
});

it('shows the values without a picture before the server was read', () => {
    show({ memory: null, usual: { ...values.usual, processes: null, start: null } });
    expect(text()).toContain('Memory for one request');
    expect(text()).not.toContain('Server memory');
});

it('opens each value in a sheet on a phone', () => {
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    show();
    expect(button('More: ')).toBeUndefined();
    press('Memory for one request');
    const sheet = document.querySelector('dialog[open]')!;
    expect(sheet.textContent).toContain('memory_limit');
    press('More: Memory');
    press('More: Memory');
    expect(sheet.textContent!.replaceAll('\u00A0', ' ')).toContain('16×192 MB=3 GB');
    expect(sheet.textContent).toContain('are missing');
    press('Done');
    expect(document.querySelector('dialog[open]')).toBeNull();
    expect(text()).toContain('was 128 MB');
    expect(button('Review and save')).toBeDefined();
});

const type = (field: HTMLInputElement, value: string) =>
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field, value);
        field.dispatchEvent(new Event('input', { bubbles: true }));
    });
const flip = (at: number) => act(() => document.querySelectorAll<HTMLInputElement>('input[role=switch]')[at]!.click());

it('blocks system commands only after it said what stops', () => {
    show();
    expect(text()).toContain('Laravel’s Process and mail through sendmail stop working there.');
    flip(0);
    expect(text()).toContain('was off');
    press('Review and save');
    expect(text()).toContain('Web pages lose exec, proc_open.');
    press('Check and save');
    expect(put.mock.calls[0]![1]).toEqual({ block_commands: true });
});

it('keeps the other settings closed, and finds them by both names', () => {
    show({ chosen: { more: { allow_url_fopen: 0 } } });
    expect(text()).toContain('1 of 2 changed');
    expect(text()).not.toContain('Files in one upload');
    press('More PHP settings');
    // What somebody chose comes first.
    expect(text().indexOf('Open web addresses')).toBeLessThan(text().indexOf('Files in one upload'));
    const search = document.querySelector<HTMLInputElement>('input[type=search]')!;
    type(search, 'FILE_UP');
    expect(text()).toContain('Files in one upload');
    expect(text()).not.toContain('Open web addresses');
    type(search, 'opcache');
    expect(text()).toContain('Sokmo has no PHP setting with “opcache”.');
    type(search, '');
    press('More: Files in one upload');
    flip(1);
    press('Review and save');
    press('Check and save');
    expect(put.mock.calls[0]![1]).toEqual({ more: { max_file_uploads: 30 } });
});

it('has the most memory a request may ask for only where PHP has it', () => {
    show({ max_memory_since: '8.5' });
    expect(text()).toContain('From PHP 8.5');
    expect(button('More: Most memory')).toBeUndefined();
    show();
    expect(text()).toContain('An app can give one of its pages more memory, without any limit.');
    press('More: Most memory');
    expect(text()).toContain('1.3 GB too much for web-1.');
    press('Use 10');
    press('Review and save');
    expect(text()).toContain(
        'No page gets more than 256 MB. One that asks for more keeps 128 MB, and can get an error.',
    );
    press('Check and save');
    expect(put.mock.calls[0]![1]).toEqual({ max_memory: 256, processes: 10 });
});

it('gives background work a limit of its own, without a trial for web pages', () => {
    show();
    expect(text()).toContain('may take as much as it needs');
    press('More: Memory for one job');
    expect(text()).toContain('A job or scheduled command that needs more is stopped.');
    expect(text()).toContain('Fits, also when all are busy');
    press('Review and save');
    expect(text()).toContain('Web pages do not notice.');
    expect(text()).toContain('needs more than 256 MB is stopped');
    expect(text()).not.toContain('Requests may finish');
    press('Save');
    expect(put.mock.calls[0]![1]).toEqual({ job_memory: 256 });
});

it('says that a reload cuts off a request after 10 seconds', () => {
    const queue = 'A deploy or an update can cut off a request after 10 seconds, so long work belongs in the queue.';
    show({ chosen: { seconds: 10 } });
    expect(text()).not.toContain(queue);
    press('More: Time');
    expect(text()).toContain(queue);
    press('Review and save');
    expect(text()).toContain('Requests may finish for up to 10 seconds. Longer ones are cut off.');
});

it('takes the limit for background work away, and checks what comes with it', () => {
    show({ chosen: { job_memory: 128 } });
    press('Less: Memory for one job');
    press('More: Time');
    press('Review and save');
    expect(text()).toContain('Sokmo checks them beside the running site first');
    expect(text()).toContain('The workers finish their jobs');
    expect(text()).not.toContain('is stopped');
    press('Check and save');
    expect(put.mock.calls[0]![1]).toEqual({ seconds: 40 });
});

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
const used: PhpUsed = {
    read_at: ago(1),
    log_read_at: ago(1),
    since: ago(6 * 1440),
    requests: 1200,
    running: 4,
    memory: { most: 62 * 1024 ** 2, at: ago(90) },
    processes: { most: 5, at: ago(30) },
    seconds: { most: 1200, at: ago(30) },
    slowest: { most: 4200, at: ago(30) },
    hits: {},
};

it('says what was really used beside each value', () => {
    show({ used });
    expect(text()).toContain('62 of 128 MB for the largest page');
    expect(text()).toContain('5 of 16 busy at once');
    expect(text()).toContain('1.2 of 30 s of work. The slowest took 4.2 s with waiting.');
    expect(text()).toContain('At most 5 of them were busy at once, 4 running now.');
    // Nothing is known about uploads yet, so the row still says what the value does.
    expect(text()).toContain('most since');
    expect(document.querySelector('[role=alert]')).toBeNull();
});

it('names the worst limit that visitors ran into, and sets values that help', () => {
    const hits = { memory: { count: 14, last: ago(5) }, fields: { count: 1, last: ago(60) } };
    show({ used: { ...used, hits } });
    expect(text()).toContain('14 requests ran out of memory');
    expect(text()).toContain('14 requests needed more');
    expect(text()).toContain('1 form lost fields');
    expect(text()).not.toContain('had more fields than PHP reads');
    press('Set to 192');
    expect(text()).toContain('Save the new value to use it');
    press('Review and save');
    press('Check and save');
    expect(put.mock.calls[0]![1]).toEqual({ memory: 192, processes: 14 });

    // A change after the last hit makes it old news.
    show({ used: { ...used, hits }, changed_at: ago(2) });
    expect(text()).not.toContain('14 requests');
    expect(text()).toContain('No request ran out of memory or time since the values changed 2 min ago');
});

it('does not say that all is well when nobody could look', () => {
    show({ used: { ...used, log_unread_since: ago(40) } });
    expect(text()).not.toContain('None of the');
    expect(text()).toMatch(/Sokmo could not read the log of this server since \d\d? \w+ \d\d:\d\d/);
});

it('says what it knows about the new values', () => {
    // The server forgot the failures from before the change.
    show({ used, changed_at: ago(120) });
    expect(text()).not.toContain('None of the');
    expect(text()).toContain('No request ran out of memory or time since the values changed 2 hr ago');

    // An older agent has them all in one number.
    const hits = { memory: { last: ago(3) } };
    show({ used: { ...used, hits }, changed_at: ago(120) });
    expect(text()).toContain('Requests ran out of memory since the values changed');
    expect(text()).toContain('Some requests needed more');
});

it('says nothing about new values before the log was read after the change', () => {
    show({ used: { ...used, log_read_at: ago(5) }, changed_at: ago(3) });
    expect(text()).not.toContain('No request ran out');
    expect(text()).not.toContain('None of the');
    show({ used: { ...used, log_read_at: ago(1) }, changed_at: ago(3) });
    expect(text()).toContain('No request ran out of memory or time since the values changed 3 min ago');
});

it('says since when it knows when the server could not count from the change on', () => {
    show({ used: { ...used, log_read_at: ago(1), failures_since: ago(8) }, changed_at: ago(12) });
    expect(text()).toContain('No request ran out of memory or time since 8 min ago');
    expect(text()).not.toContain('since the values changed');
    show({ used: { ...used, log_read_at: ago(1), failures_since: ago(13) }, changed_at: ago(12) });
    expect(text()).toContain('since the values changed 12 min ago');
    // A change from before these days: every request here had the values of now.
    show({ used: { ...used, failures_since: used.since }, changed_at: ago(20 * 1440) });
    expect(text()).toContain('None of the 1,200 requests since');
});

it('suggests a limit when the app gives its pages more memory by itself', () => {
    const raised = { ...used, memory: { most: 400 * 1024 ** 2, at: ago(90) } };
    show({ used: raised });
    expect(text()).toContain('The app gave a page 400 MB');
    expect(text()).toContain('400 MB for the largest page');
    expect(text()).not.toContain('400 of 128 MB');
    expect(text()).toContain('Fits with 128 MB for each, but the app gave a page more');
    press('Set to 512');
    expect(text()).toContain('Save the new value to use it');
    press('Review and save');
    press('Check and save');
    expect(put.mock.calls[0]![1]).toEqual({ memory: 512, max_memory: 512, processes: 5 });

    // Older PHP has no such limit, and one that is there needs no suggestion.
    show({ used: raised, max_memory_since: '8.5' });
    expect(text()).not.toContain('The app gave a page');
    show({ used: raised, chosen: { max_memory: 512 } });
    expect(text()).not.toContain('The app gave a page');
});

it('names the largest page when the new values are too small for it', () => {
    show({ used: { ...used, memory: { most: 400 * 1024 ** 2, at: ago(90) } } });
    press('More: Most memory');
    press('Review and save');
    expect(text()).toContain('The largest page of the last days took 400 MB. It would get an error.');
});

it('says in one sentence that all is well, and only then', () => {
    const well = 'ran out of memory or time';
    show({ used });
    expect(text()).toContain('None of the 1,200 requests since');
    expect(text()).toContain(well);
    show({ used: { ...used, requests: 1 } });
    expect(text()).toContain('No request since');
    show({ used: { ...used, requests: 0 } });
    expect(text()).not.toContain(well);
    show();
    expect(text()).not.toContain(well);
    show({ used: { ...used, hits: { processes: { count: 2, last: ago(5) } } } });
    expect(text()).not.toContain(well);
});

it('tells people who may not change values only what happened', () => {
    show({ used: { ...used, hits: { seconds: { count: 1, last: ago(5) } } } }, false);
    expect(text()).toContain('1 request took too long, and PHP stopped it');
    expect(button('Set to')).toBeUndefined();
});

it('names the panel in the memory kept away from PHP', () => {
    show({ memory: { total: 1963, kept: 896, database: true, panel: true } });
    expect(text()).toContain('System, database, and Sokmo panel');
    expect(text()).toMatch(/896\sMB, always kept/);
});
