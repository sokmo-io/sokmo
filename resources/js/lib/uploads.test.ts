import { readFileSync } from 'node:fs';

import { expect, it } from 'vite-plus/test';

import type { ProtectionFiles, RefusedFile, SiteProtection } from '@/types/models';

import {
    ARRIVE_NEEDS,
    coversPage,
    filesShown,
    isLivewire,
    kindOf,
    reasonOf,
    sayUploads,
    whyNotAllowed,
} from './uploads';

const on = { on: true, arrive: { on: true, needs: null }, open: { on: true } };
const site = (mode: SiteProtection['mode'], uploads: Partial<SiteProtection['uploads']> = {}) =>
    ({ mode, uploads: { ...on, ...uploads } }) as SiteProtection;
const files: ProtectionFiles = { reached: 214, scripts: 4, unchecked: 2, at_least: false };
const file: RefusedFile = {
    at: '2026-12-25T10:00:00Z',
    why: 'no_picture',
    says: 'jpg',
    size: 2150,
    path: '/profile/photo',
    address: '203.0.113.24',
    same_visitor: 3,
    refused: true,
    never: false,
    allow: null,
};

it('counts each file once, whatever the mode is', () => {
    const cases = [site('on'), site('watch'), site('on', { open: { on: false } }), site('on', { on: false })];
    for (const one of cases) {
        const { sent, reached, scripts, unchecked, refused } = filesShown(one, files, 3);
        expect(sent).toBe(223);
        expect(reached + (scripts ?? 0) + unchecked + refused).toBe(sent);
    }
});

it('names the files that open without scripts only while they do', () => {
    expect(filesShown(site('on'), files, 3)).toMatchObject({ reached: 214, scripts: 4 });
    expect(filesShown(site('watch'), files, 3)).toMatchObject({ reached: 218, scripts: null });
    expect(filesShown(site('on', { open: { on: false } }), files, 3)).toMatchObject({ reached: 218, scripts: null });
});

it('says what the check does in each mode', () => {
    expect(sayUploads(site('on'))).toBe('Refuses scripts, also when they pretend to be a photo.');
    expect(sayUploads(site('watch'))).toBe('Counts scripts, also when they pretend to be a photo.');
    expect(sayUploads(site('on', { on: false }))).toBe('Files are not checked.');
    expect(sayUploads(site('on', { arrive: { on: false, needs: null } }))).toBe(
        'Files are not checked when they arrive. SVG and HTML files open without scripts.',
    );
    expect(sayUploads(site('on', { arrive: { on: false, needs: null }, open: { on: false } }))).toBe(
        'Both parts are off.',
    );
});

it('does not say that files are looked at where that cannot work', () => {
    const php = { arrive: { on: true, needs: 'php' as const } };
    const own = { arrive: { on: true, needs: 'own_prepend' as const } };
    expect(sayUploads(site('on', php))).toBe('SVG and HTML files open without scripts.');
    expect(sayUploads(site('watch', php))).toBe('With On, SVG and HTML files open without scripts.');
    expect(sayUploads(site('on', own))).toBe(
        'Files are not checked when they arrive. SVG and HTML files open without scripts.',
    );
    expect(sayUploads(site('on', { ...own, open: { on: false } }))).toBe('Files are not checked.');
    expect(ARRIVE_NEEDS.own_prepend).toContain('auto_prepend_file in public/.user.ini');
});

it('reads the ending of a name', () => {
    expect(kindOf('jpg')).toEqual({ kind: 'photo', name: 'Photo, JPG' });
    expect(kindOf('pdf').name).toBe('Document, PDF');
    expect(kindOf('svg').name).toBe('Drawing, SVG');
    expect(kindOf('html')).toEqual({ kind: 'page', name: 'Web page, HTML' });
    expect(kindOf('phtml')).toEqual({ kind: 'script', name: 'Script, PHTML' });
    expect(kindOf('zip').name).toBe('File, ZIP');
    expect(kindOf('').name).toBe('No ending');
    expect(kindOf('other').name).toBe('An ending that Sokmo does not know');
});

it('gives one reason only when it is the reason of all of them', () => {
    expect(reasonOf([file, file], 2)).toBe('Said to be a photo. It is not one.');
    expect(reasonOf([file, { ...file, why: 'script' }], 2)).toBe('Scripts and false photos.');
    expect(reasonOf([file], 30)).toBe('Scripts and false photos.');
    expect(reasonOf([], 3)).toBe('Scripts and false photos.');
});

it('says why a page cannot be allowed', () => {
    const allowed = (value: string, check: 'uploads' | 'site' = 'uploads') => [
        { id: 'a', what: 'path' as const, value, check, by: null, at: file.at },
    ];
    expect(whyNotAllowed({ ...file, allow: { what: 'path', check: 'uploads', path: file.path } }, [])).toBeNull();
    expect(whyNotAllowed({ ...file, why: 'server_file' }, allowed('/profile/*'))).toBe(
        'This can never be allowed, on any page.',
    );
    expect(whyNotAllowed(file, allowed('/profile/*'))).toBe('This page is allowed now.');
    // Sent as `/profile%2Fphoto`, which PHP does not allow.
    expect(whyNotAllowed({ ...file, never: true }, allowed('/profile/*'))).toBe(
        'Sokmo cannot allow a page with this address.',
    );
    expect(whyNotAllowed({ ...file, never: true, path: '/orders/…/photo' }, [])).toContain('only a part');
    expect(whyNotAllowed(file, allowed('/profile/photo', 'site'))).toBe('Sokmo cannot allow a page with this address.');
    expect(whyNotAllowed({ ...file, path: '/orders/…/photo' }, [])).toBe(
        'Sokmo knows only a part of this address, so it cannot allow the page.',
    );
});

it('knows which pages an allowed one covers, as PHP does', () => {
    const table = readFileSync('crates/sokmo-engine/tests/uploads/allowed-pages.json', 'utf8');
    const examples = JSON.parse(table) as Array<{ allowed: string; page: string; covers: boolean }>;
    expect(examples.length).toBeGreaterThan(9);
    for (const { allowed, page, covers } of examples)
        expect(coversPage(allowed, page), `${allowed} for ${page}`).toBe(covers);
});

it('knows the page where Livewire takes files', () => {
    expect(isLivewire('/livewire/upload-file')).toBe(true);
    expect(isLivewire('/livewire-1a2b3c4d/upload-file')).toBe(true);
    expect(isLivewire('/profile/upload-file')).toBe(false);
});
