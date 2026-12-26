// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { SiteDetail } from '@/types/models';
import type { AppOutput } from '@/types/pages';

import { AppOutputNotice } from './AppOutputNotice';

const mock = vi.hoisted(() => ({ post: vi.fn(), on: () => () => {} }));
vi.mock('@inertiajs/react', () => ({ Link: 'a', router: mock }));

const site = { id: 'shop', name: 'shop', base_dir: '/home/shop/shop', release_id: 2 } as SiteDetail;
let root: Root;
const text = () => (document.body.textContent ?? '').replaceAll('\u00a0', ' ');
const button = (label: string) =>
    [...document.querySelectorAll('button')].find((item) => item.textContent?.trim().startsWith(label));

function show(output: Partial<AppOutput>, canManage = true) {
    act(() =>
        root.render(
            <AppOutputNotice
                site={site}
                output={{ log: null, size: null, mail: null, waiting: false, ...output }}
                canManage={canManage}
                locked={false}
            />,
        ),
    );
}

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.clearAllMocks();
});

it('says where the log goes, how large the file is, and brings it back', () => {
    show({ log: 'file', size: 1.2e9, mail: 'log' });
    expect(text()).toContain('Errors do not show here, and the file grows without a limit: 1.2 GB now.');
    expect(text()).toContain('/home/shop/shop/shared/storage/logs/laravel.log');
    expect(text()).toContain('Mail is written to the log and reaches nobody.');

    act(() => button('Show errors here')!.click());
    expect(mock.post).not.toHaveBeenCalled();
    act(() => button('Save and restart')!.click());
    expect(mock.post.mock.lastCall!.slice(0, 2)).toEqual([
        '/sites/shop/environment',
        { key: 'LOG_CHANNEL', value: 'stderr', restart: true },
    ]);
});

it('names no size that it does not know, and gives the button only to who may use it', () => {
    show({ log: 'file' }, false);
    expect(text()).toContain('the file grows without a limit.');
    expect(document.querySelector('button, a')).toBeNull();
});

it('says that the way back is saved, and is not in use yet', () => {
    show({ waiting: true });
    expect(text()).toContain('The app uses them after its next restart.');
    expect(button('Show errors here')).toBeUndefined();
    show({ waiting: true, log: 'file' });
    expect(text()).toContain('This app writes its log to a file.');
    expect(text()).not.toContain('next restart');
});

it('is quiet when all is well, and speaks of mail alone', () => {
    show({});
    expect(text()).toBe('');
    show({ mail: 'unset' });
    expect(text()).toContain('MAIL_MAILER is not set, so mail reaches nobody.');
    expect(document.querySelector('a')?.getAttribute('href')).toBe('/sites/shop/environment');
    expect(button('Show errors here')).toBeUndefined();
});
