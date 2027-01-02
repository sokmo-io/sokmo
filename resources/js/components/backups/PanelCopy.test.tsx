// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vite-plus/test';

import { pick } from '@/components/pickerTesting';
import BackupsIndex from '@/pages/Backups/Index';
import type { PanelCopyState } from '@/types/models';
import type { BackupsIndexPageProps } from '@/types/pages';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({
        url: '/backups?view=history',
        flash: {},
        props: {
            auth: { user: { name: 'Ada' } },
            team: { id: 'a' },
            teams: [{ id: 'a', name: 'Team', role: 'owner' }],
        },
    }),
}));

const one = { id: 'one', name: 'Offsite', endpoint: 'https://s3.example.com', bucket: 'acme-files', prefix: null };
const two = { id: 'two', name: 'Second', endpoint: 'https://s3.example.com', bucket: 'acme-more', prefix: null };
const props: BackupsIndexPageProps = {
    view: 'history',
    sites: [],
    nights: { zone: 'UTC', dates: [], reasons: [] },
    summary: null,
    new_sites: null,
    without_database: 0,
    storage: [one],
    can_plan: true,
    backups: [],
    newer_page: null,
    older_page: null,
    backup_key: { public_key: 'age1example', downloaded_at: '2026-12-01T00:00:00Z' },
    can_download_key: true,
    can_stop: true,
    can_manage: true,
};
const ago = (days: number) => new Date(Date.now() - days * 86_400_000 - 60_000).toISOString();
const well: PanelCopyState = {
    storage: { id: 'one', name: 'Offsite', endpoint: 'https://s3.example.com', bucket: 'acme-files' },
    last_good: { at: ago(0), bytes: 84_000_000, release: 'v0.2.0' },
    active: false,
    unknown: false,
    problem: null,
    without: 0,
    downloaded_at: ago(20),
    file_outdated: null,
    settings_unreadable: false,
    nights: Array(14).fill('saved'),
};
const never: PanelCopyState = { ...well, storage: null, last_good: null, downloaded_at: null, nights: [] };

let root: Root;
let reload: MockInstance<typeof router.reload>;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const show = (panel_copy: PanelCopyState | null, more: Partial<BackupsIndexPageProps> = {}) =>
    act(() => root.render(<BackupsIndex {...props} {...more} panel_copy={panel_copy} />));
const text = () => document.body.textContent ?? '';
const card = () => document.querySelector('[aria-labelledby="panel-copy-title"]');
const buttons = (from: Element | null = card()) => Array.from(from!.querySelectorAll<HTMLElement>('button, a'));
const names = () => buttons().map((item) => item.textContent?.replace(/(Preparing|Starting)$/, ''));
const press = (label: string, from?: Element | null) =>
    act(async () =>
        buttons(from)
            .find((item) => item.textContent?.startsWith(label))!
            .click(),
    );
const open = () => Array.from(document.querySelectorAll('dialog[open]'));

it('is only for the owner of the panel, and the others keep the card of their key', () => {
    show(null);
    expect(card()).toBeNull();
    expect(text()).toContain('Backup key');
    // The key of the team stays in reach until the recovery file takes its place.
    show(never);
    expect(text()).toContain('Sokmo has no copy of itself');
    // Sites on the server of the panel stop with it.
    expect(text()).not.toContain('your sites go on');
    expect(text()).toContain('Backup key');
    show(well);
    expect(text()).toContain('Sokmo can come back');
    expect(text()).toContain('Starts with Sokmo 0.2.0');
    expect(text()).not.toContain('Backup key');
});

it('turns on with one press, asks which storage when there are two, and leads to Storage when there is none', async () => {
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    show(never);
    await press('Copy Sokmo every night');
    expect(visit).toHaveBeenCalledWith('/backups/panel', expect.objectContaining({ method: 'put' }));

    visit.mockClear();
    show(never, { storage: [one, two] });
    await press('Copy Sokmo every night');
    expect(visit).not.toHaveBeenCalled();
    expect(open()[0].textContent).toContain('Bucket acme-files');
    pick('Storage connection', 'Second');
    expect(open()[0].textContent).toContain('Bucket acme-more');

    show(never, { storage: [] });
    expect(buttons()[0].getAttribute('href')).toBe('/storage');
});

it('says almost safe until the file is kept, and saves it without showing it', async () => {
    const request = vi.spyOn(http.getClient(), 'request').mockResolvedValue({
        status: 200,
        headers: {},
        data: '{"name":"file.txt","content":"THE SECRET","receipt":"mark"}',
    });
    const save = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:file');
    show({ ...well, downloaded_at: null }, { backup_key: null });
    expect(text()).toContain('Almost safe: keep your recovery file');
    expect(text()).toContain('Never downloaded');
    expect(text()).toContain('No way back yet');
    // One file to keep, not two.
    expect(text()).not.toContain('Save your backup key first');
    await press('Download the file');
    expect(request.mock.calls[0][0]).toMatchObject({ method: 'post', url: '/backups/recovery-file' });
    expect(await (save.mock.calls[0][0] as Blob).text()).toBe('THE SECRET');
    const report = { method: 'put', url: '/backups/recovery-file', data: { receipt: 'mark' } };
    expect(request.mock.calls[1][0]).toMatchObject(report);
    expect(document.documentElement.outerHTML).not.toContain('THE SECRET');
    expect(reload).toHaveBeenCalledWith({ only: ['panel_copy', 'backup_key'] });

    show({ ...well, last_good: null, active: true });
    expect(text()).toContain('Almost safe: the first copy is on its way');
});

it('does not take a file as kept that the panel heard nothing of', async () => {
    const answers = [Promise.reject(new Error('cut')), Promise.reject(new Error('cut'))];
    answers.forEach((answer) => answer.catch(() => {}));
    const file = { status: 200, headers: {}, data: '{"name":"file.txt","content":"THE SECRET","receipt":"mark"}' };
    const request = vi.spyOn(http.getClient(), 'request').mockReturnValueOnce(answers[0]);
    const save = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:file');
    show({ ...well, downloaded_at: null });
    await press('Download the file');
    expect(save).not.toHaveBeenCalled();
    expect(text()).toContain('Couldn’t get the recovery file. Try again.');

    request.mockResolvedValueOnce(file).mockReturnValueOnce(answers[1]);
    await press('Download the file');
    expect(save).toHaveBeenCalledOnce();
    expect(text()).toContain('Couldn’t get the recovery file. Try again.');
    expect(reload).not.toHaveBeenCalled();
});

it('asks for a new file when the keys, the place or the settings changed, and says why', () => {
    show({ ...well, file_outdated: 'keys' });
    for (const words of [
        'Your recovery file is too old',
        'The keys of Sokmo changed after your download',
        'Recovery file too old',
        'Needs the new file',
    ])
        expect(text()).toContain(words);
    expect(text()).not.toContain('Starts with Sokmo');
    expect(names()).toEqual(['Download the new file']);

    show({ ...well, last_good: null, active: true, file_outdated: 'place' });
    expect(text()).toContain('The copies now go to another place');
    expect(text()).toContain('No way back yet');

    show({ ...well, file_outdated: 'settings' });
    expect(text()).toContain('Your file does not list your own settings as they are now');
    expect(names()).toEqual(['Download the new file']);

    show({ ...well, problem: 'Could not connect to Offsite.', without: 2, file_outdated: 'place' });
    expect(text()).toContain('No new copy of Sokmo for 2 nights');
    expect(text()).toContain('Needs the new file');
    expect(names()).toEqual(['Download the new file', 'Copy now']);
});

it('keeps the download but cannot promise a way back when the settings are unreadable', () => {
    const unreadable = { ...well, settings_unreadable: true };
    show(unreadable);
    expect(text()).not.toContain('Sokmo can come back');
    expect(text()).not.toContain('Starts with Sokmo');
    expect(text()).toContain('Sokmo could not read its settings, so nobody knows whether the file is complete.');
    expect(names()).toEqual(['Download the file again']);

    show({ ...unreadable, problem: 'The disk is full.' });
    expect(text()).toContain('The disk is full.');
    expect(text()).toContain('Sokmo could not read its settings');
    expect(names()).toEqual(['Download the file again', 'Copy now']);
});

it('shows the warning on a phone even before the first download', () => {
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    show({ ...well, settings_unreadable: true });
    expect(card()?.textContent).toContain('Sokmo could not read its settings');
    show({ ...well, settings_unreadable: true, downloaded_at: null });
    expect(card()?.textContent).toContain('Sokmo could not read its settings');
    expect(names()).toEqual(['Download the file']);
});

it('says why there is no new copy, how old the last one is, and copies now', async () => {
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    const problem = 'Could not connect to Offsite.';
    const failed = { ...well, last_good: { ...well.last_good!, at: ago(3) }, problem, without: 3 };
    show(failed);
    for (const words of [
        'No new copy of Sokmo for 3 nights',
        problem,
        'It is kept, 84\u00a0MB',
        'Comes back 3 days old',
    ])
        expect(text()).toContain(words);
    expect(card()!.className).toContain('border-danger-line');
    expect(names()).toEqual(['Copy now']);
    await press('Copy now');
    expect(visit).toHaveBeenCalledWith('/backups/panel', expect.objectContaining({ method: 'post' }));

    show({ ...failed, last_good: { ...well.last_good!, at: ago(0) }, without: 0 });
    expect(text()).toContain('The newest copy of Sokmo failed');
    // The file stays in reach while nothing works.
    show({ ...failed, last_good: null, downloaded_at: null });
    expect(text()).toContain('Sokmo has no copy of itself yet');
    expect(text()).not.toContain('Comes back');
    expect(names()).toEqual(['Download the file', 'Copy now']);
});

it('is one row on a phone when all is well, and shows one sheet at a time', async () => {
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    show(well, { storage: [one, two] });
    expect(card()).toBeNull();
    await press('Sokmo can come back', document.body);
    expect(open()[0].textContent).toContain('Recovery file downloaded');
    expect(open()[0].textContent).toContain('Look that you still have the file.');
    expect(document.body.textContent).not.toContain('stored');
    await press('Change storage', open()[0]);
    expect(open().map((sheet) => sheet.querySelector('h2')?.textContent)).toEqual(['Storage for the copies of Sokmo']);
});

it('says that the state of the newest copy is unknown', () => {
    const show = (copy: Partial<PanelCopyState>) => {
        act(() =>
            root.render(<BackupsIndex {...props} panel_copy={{ ...well, unknown: true, active: true, ...copy }} />),
        );
        return document.querySelector('[aria-labelledby=panel-copy-title]')!.textContent;
    };
    const first = show({ last_good: null });
    expect(first).toContain('Unknown');
    expect(first).not.toContain('Making the first copy');
    expect(first).not.toContain('on its way');
    const nights = [...Array(13).fill('saved'), 'unknown'] as PanelCopyState['nights'];
    const later = show({ nights });
    expect(later).toContain('Newest copy: Unknown');
    expect(later).toContain('not known');
    const failing = show({ problem: 'The disk is full.' });
    expect(failing).toContain('Newest copy: Unknown');
    expect(failing).not.toContain('The newest copy of Sokmo failed');
    expect(failing).not.toContain('Sokmo tries again');
});
