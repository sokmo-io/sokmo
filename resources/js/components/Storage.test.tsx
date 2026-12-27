// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Storage from '@/pages/Storage/Index';
import type { StorageConnection } from '@/types/models';
import { AttachStorage } from './AttachStorage';
import { pick } from './pickerTesting';

const page = vi.hoisted(() => ({
    url: '/storage',
    flash: {},
    props: {
        auth: { user: { name: 'Ada' } },
        team: { id: 'active' },
        teams: [{ id: 'active', name: 'Team', role: 'admin' }],
    },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
}));

const backups: StorageConnection = {
    id: 'storage-1',
    name: 'Backups',
    endpoint: 'https://s3.example.com',
    region: 'eu-west-1',
    bucket: 'acme-files',
    prefix: null,
    key_hint: '…WXYZ',
    tested_at: '2026-12-22T01:00:00Z',
    backups: 0,
    copies: { sites: 0, bytes: 0, newest: null, panel: false },
    sites: [],
    sites_with_key: [],
    test_error: 'There is no bucket named acme-files at this endpoint.',
};

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

function button(label: string) {
    return Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.trim().startsWith(label));
}

function field(label: string) {
    const found = Array.from(document.querySelectorAll('label')).find((item) => item.textContent?.trim() === label);
    return document.getElementById(found!.htmlFor) as HTMLInputElement;
}

function openDetails() {
    const row = Array.from(document.querySelectorAll<HTMLElement>('button[aria-haspopup="dialog"]'));
    act(() => row.find((item) => item.textContent?.includes('acme-files'))!.click());
}

it('shows why a test failed, and offers no changes to people who only read', () => {
    act(() => root.render(<Storage connections={[backups]} can_manage={false} />));
    openDetails();
    expect(document.body.textContent).toContain('There is no bucket named acme-files');
    expect(document.body.textContent).toContain('Read only');
    expect(button('Test connection')).toBeUndefined();
    expect(button('Connect a bucket')).toBeUndefined();
});

it('says whose storage it is and what it holds', () => {
    const connections: StorageConnection[] = [
        {
            ...backups,
            endpoint: 'https://sgp1.digitaloceanspaces.com',
            region: 'sgp1',
            copies: { sites: 3, bytes: 2_100_000_000, newest: '2026-12-22T01:00:00Z', panel: true },
        },
        { ...backups, id: 'b', name: 'Files', sites: ['shop.example.com'] },
        { ...backups, id: 'c', name: 'New' },
        { ...backups, id: 'd', name: 'Leaving', backups: 1 },
    ];
    act(() => root.render(<Storage connections={connections} can_manage />));
    const rows = Array.from(document.querySelectorAll('button[aria-haspopup="dialog"]'), (row) => row.textContent);
    expect(rows[0]).toContain('DigitalOcean Spaces, Singapore');
    expect(rows[0]).toContain('Copies of 3 sites and Sokmo');
    expect(rows[0]).toMatch(/2\.1\sGB, newest/);
    expect(rows[1]).toContain('s3.example.com');
    expect(rows[1]).toContain('Used by 1 siteshop.example.com');
    expect(rows[2]).toContain('Not used yet');
    expect(rows[3]).toContain('No finished copy1 backup on the way in or out');
});

it('asks before it removes one, in place of the details', () => {
    act(() => root.render(<Storage connections={[backups]} can_manage />));
    openDetails();
    act(() => button('Remove')!.click());
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(1);
    expect(document.querySelector('dialog[open]')?.textContent).toContain('Remove Backups?');
    act(() => button('Cancel')!.click());
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(1);
    expect(document.querySelector('dialog[open]')?.textContent).toContain('eu-west-1');
});

it('edits without the saved keys, and asks for them on a new connection', () => {
    vi.spyOn(router, 'put').mockImplementation(() => {});
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<Storage connections={[backups]} can_manage />));
    openDetails();
    act(() => button('Edit')!.click());
    expect(field('Endpoint').value).toBe('https://s3.example.com');
    expect(field('Access key').value).toBe('');
    expect(field('Secret key').value).toBe('');
    expect(field('Secret key').type).toBe('password');
    for (const label of ['Region', 'Access key', 'Secret key']) {
        for (const mark of ['data-1p-ignore', 'data-bwignore', 'data-lpignore', 'data-form-type']) {
            expect(field(label).hasAttribute(mark)).toBe(true);
        }
    }
    act(() => document.querySelector<HTMLButtonElement>('[aria-label="Show secret key"]')!.click());
    expect(field('Secret key').type).toBe('text');
    expect(field('Secret key').autocomplete).toBe('new-password');
    act(() => button('Test and save')!.click());
    expect(field('Secret key').type).toBe('password');

    act(() => button('Cancel')!.click());
    act(() => button('Connect a bucket')!.click());
    act(() => button('Connect and test')!.click());
    expect(document.body.textContent).toContain('Enter the secret key.');
    expect(post).not.toHaveBeenCalled();
});

it('keeps the form with the reason at its field, and can save anyway', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    act(() => root.render(<Storage connections={[backups]} can_manage />));
    openDetails();
    act(() => button('Edit')!.click());
    expect(button('Save anyway')).toBeUndefined();
    act(() => button('Test and save')!.click());
    expect(put.mock.lastCall![1]).toMatchObject({ save_anyway: false });
    act(() =>
        put.mock.lastCall![2]!.onError!({
            bucket: 'There is no bucket named acme-files at this endpoint.',
            test: 'The test did not work, so nothing is saved yet.',
        }),
    );
    expect(field('Bucket').getAttribute('aria-invalid')).toBe('true');
    expect(document.querySelector('dialog[open]')?.textContent).toContain('nothing is saved yet');

    act(() => button('Save anyway')!.click());
    expect(put.mock.lastCall![1]).toMatchObject({ save_anyway: true });
});

it('says which .env keys it adds and which it replaces', () => {
    const connections = [
        {
            id: 'a',
            name: 'Files',
            endpoint: 'https://s3.example.com',
            bucket: 'acme-files',
            prefix: null,
            for_backups: false,
        },
        {
            id: 'b',
            name: 'Uploads',
            endpoint: 'https://s3.example.com',
            bucket: 'acme-uploads',
            prefix: 'shop',
            for_backups: false,
        },
    ];
    act(() =>
        root.render(
            <AttachStorage
                siteId="site-1"
                connections={connections}
                existing={['AWS_ACCESS_KEY_ID', 'AWS_PREFIX']}
                live
                healthPath="/up"
            />,
        ),
    );
    act(() => button('Use storage')!.click());
    const text = () => document.querySelector('dialog, [role="dialog"]')!.textContent;
    expect(text()).toContain('ReplacesAWS_ACCESS_KEY_ID');
    expect(text()).toContain('RemovesAWS_PREFIX');
    expect(text()).toContain('its queue or email uses the same AWS keys');

    pick('Storage connection', 'Uploads');
    expect(text()).toContain('ReplacesAWS_ACCESS_KEY_ID, AWS_PREFIX');
    expect(text()).not.toContain('Removes');
});

it('sends a team without a bucket to the Storage page', () => {
    act(() =>
        root.render(<AttachStorage siteId="site-1" connections={[]} existing={[]} live={false} healthPath="/up" />),
    );
    act(() => button('Use storage')!.click());
    expect(document.querySelector('a[href="/storage"]')?.textContent).toContain('Open Storage');
});

it('does not offer the storage of the backups to a site', () => {
    const kept = {
        id: 'a',
        name: 'Backups',
        endpoint: 'https://s3.example.com',
        bucket: 'acme-files',
        prefix: null,
        for_backups: true,
    };
    const uploads = {
        id: 'b',
        name: 'Uploads',
        endpoint: 'https://s3.example.com',
        bucket: 'acme-uploads',
        prefix: null,
        for_backups: false,
    };
    const show = (connections: (typeof kept)[]) =>
        act(() =>
            root.render(
                <AttachStorage siteId="site-1" connections={connections} existing={[]} live={false} healthPath="/up" />,
            ),
        );
    show([kept]);
    act(() => button('Use storage')!.click());
    expect(document.querySelector('dialog')!.textContent).toContain('Connect a second bucket');
    expect(document.querySelector('a[href="/storage"]')).not.toBeNull();

    show([kept, uploads]);
    expect(document.querySelector('[role="combobox"]')?.textContent).toContain('Uploads');
    act(() => document.querySelector<HTMLButtonElement>('[role="combobox"]')!.click());
    const options = Array.from(document.querySelectorAll('[role="option"]'));
    expect(options.map((option) => option.getAttribute('aria-disabled'))).toEqual(['true', null]);
    expect(options[0].textContent).toContain('For your backups');
});

it('names the sites that share storage with the backups', () => {
    const sites = ['a.example.com', 'b.example.com', 'c.example.com', 'd.example.com'];
    act(() => root.render(<Storage connections={[{ ...backups, sites_with_key: sites }]} can_manage />));
    expect(document.body.textContent).toContain('4 sites share storage with your backups');
    expect(document.body.textContent).toContain('a.example.com, b.example.com, c.example.com and 1 more have the key');

    act(() => root.render(<Storage connections={[backups]} can_manage />));
    expect(document.body.textContent).not.toContain('storage with your backups');
});
