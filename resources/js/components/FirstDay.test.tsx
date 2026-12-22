// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { SiteDetail } from '@/types/models';

import { FirstDeploy } from './FirstDeploy';
import { MissingAddress } from './MissingAddress';
import { PasteEnv } from './PasteEnv';

const mock = vi.hoisted(() => ({ post: vi.fn(), request: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    router: { post: mock.post, on: () => () => {} },
}));
vi.mock('@/lib/panelHttp', async (original) => ({ ...(await original<object>()), panelJson: mock.request }));

let root: Root;
const text = () => document.body.textContent ?? '';
const button = (label: string) =>
    [...document.querySelectorAll('button')].find((item) => item.textContent?.includes(label));
const show = (node: ReactNode) => act(async () => root.render(node));
const press = (label: string) => act(async () => button(label)!.click());

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    mock.request.mockReturnValue(new Promise(() => {}));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.clearAllMocks();
});

const site = {
    id: 'shop',
    name: 'shop',
    domain: 'shop.example.com',
    branch: 'main',
    server_name: 'web-1',
    server_ip: '203.0.113.7',
    setup_status: 'ok',
} as SiteDetail;
const list = (changes: Partial<SiteDetail> = {}, rest = {}) => (
    <FirstDeploy
        site={{ ...site, ...changes }}
        keys={3}
        canManage
        canDeploy
        onEnvironment={vi.fn()}
        onDeploy={vi.fn()}
        {...rest}
    />
);

it('offers the first deploy only after the setup, and only to people who may', async () => {
    await show(list());
    expect(text()).toContain('Set up on web-1: Done');
    expect(text()).toContain('3 keys set.');
    expect(button('Deploy now')).toBeDefined();
    for (const setup_status of ['pending', 'running', 'failed'] as const) {
        await show(list({ setup_status }));
        expect(button('Deploy now')).toBeUndefined();
        expect(text()).toContain('Possible once the setup is done.');
    }
    await show(list({}, { canDeploy: false, canManage: false }));
    expect(button('Deploy now')).toBeUndefined();
    expect(button('Open environment')).toBeUndefined();
    expect(text()).toContain('shop.example.com must point to 203.0.113.7.');
});

it('names the setting, the file and the restart for a panel without HTTPS', async () => {
    await show(<MissingAddress address={{ current: 'http://203.0.113.9', file: '/srv/panel/.env', local: false }} />);
    for (const words of ['http://203.0.113.9', '/srv/panel/.env', 'APP_URL=https://', 'systemctl restart']) {
        expect(text()).toContain(words);
    }
    await show(<MissingAddress address={{ current: 'http://localhost', file: '.env', local: true }} />);
    expect(text()).not.toContain('systemctl');
});

it('compares a pasted .env first and saves only what is ticked, once', async () => {
    mock.request.mockResolvedValue({
        keys: [
            { key: 'MAIL_TOKEN', state: 'new' },
            { key: 'APP_ENV', state: 'changed', hold: 'The site’s own value fits a live site.' },
            { key: 'LOG_LEVEL', state: 'same' },
        ],
    });
    await show(
        <PasteEnv
            siteId="shop"
            open
            initial={'MAIL_TOKEN=hunter2\nAPP_ENV=local\nLOG_LEVEL=info\nbroken hunter3'}
            live
            healthPath="/up"
            onClose={vi.fn()}
        />,
    );
    expect(text()).toContain('1 note about the text');
    await press('Check 3 keys');
    expect(mock.request).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ url: '/sites/shop/environment/import/preview' }),
    );
    expect(mock.post).not.toHaveBeenCalled();
    expect(text()).toContain('1 the same: LOG_LEVEL');
    expect(text()).toContain('The site’s own value fits a live site.');
    expect(document.body.innerHTML).not.toMatch(/hunter[23]/);

    await press('Save 1 key and restart');
    expect(mock.post).toHaveBeenCalledExactlyOnceWith(
        '/sites/shop/environment/import',
        { entries: [{ key: 'MAIL_TOKEN', value: 'hunter2', expand: false }], restart: true },
        expect.anything(),
    );
});
