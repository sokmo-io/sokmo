// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { SiteDetail, SitePhp } from '@/types/models';

import { ChangePhp } from './SitePhp';

const panelJson = vi.hoisted(() => vi.fn());
vi.mock('@/lib/panelHttp', () => ({ panelJson, responseStatus: () => 502 }));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    panelJson.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const site = { id: 'shop', name: 'shop', server_name: 'web-1', health_path: '/up' } as SiteDetail;
const php: SitePhp = {
    version: '8.4',
    state: 'supported',
    choices: [
        { version: '8.6', state: 'new', installed: false },
        { version: '8.5', state: 'suggested', installed: true },
        { version: '8.4', state: 'supported', installed: true },
        { version: '8.3', state: 'security_only', installed: false },
    ],
};
async function open() {
    act(() => root.render(<ChangePhp site={site} php={php} close={() => {}} />));
    await act(() => new Promise((done) => setTimeout(done, 5)));
}
const radio = (version: string) => document.querySelector<HTMLInputElement>(`input[value="${version}"]`)!;
const submit = () => document.querySelector<HTMLButtonElement>('button[type=submit]')!;

it('marks the versions that the app does not accept, and does not choose one of them', async () => {
    panelJson.mockResolvedValue({
        refused: [
            { version: '8.5', blocked_by: 'acme/pdf' },
            { version: '8.3', blocked_by: null },
        ],
    });
    await open();
    expect(panelJson).toHaveBeenCalledWith(expect.objectContaining({ url: '/sites/shop/php-version' }));
    expect(radio('8.5').disabled && radio('8.3').disabled).toBe(true);
    expect(document.body.textContent).toContain('acme/pdf does not accept it');
    expect(document.body.textContent).toContain('composer.json does not accept it');
    expect(radio('8.5').checked).toBe(false);
    expect(submit().disabled).toBe(true);
    act(() => radio('8.6').click());
    expect(submit().disabled).toBe(false);
    expect(submit().textContent).toContain('Try PHP 8.6');
});

it('offers every version when the repository cannot be read', async () => {
    panelJson.mockRejectedValue(new Error('no'));
    await open();
    expect(document.body.textContent).toContain('could not read which versions your app accepts');
    expect(radio('8.3').disabled).toBe(false);
    expect(radio('8.5').checked).toBe(true);
    expect(submit().disabled).toBe(false);
});
