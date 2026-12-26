// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { NewReleaseCard, PanelReleaseNotice, ReleaseGoneCard } from './PanelUpdate';

const { page, post, poll } = vi.hoisted(() => ({ page: { props: {} as object }, post: vi.fn(), poll: vi.fn() }));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { post },
    useForm: () => ({ post, processing: false, errors: {} }),
    usePage: () => page,
    usePoll: (interval: number, ask: () => { only: string[] }) => {
        poll(interval, ask().only);
        return { start: vi.fn(), stop: vi.fn() };
    },
}));
vi.mock('@/hooks/useWide', () => ({ useRoomy: () => true, useWide: () => true }));

const COMMAND = 'curl -fsSL https://sokmo.io/install.sh | sudo bash';
const HOLE = 'Anyone with a link could read the log of a deploy.';
const release = {
    version: 'v0.1.2',
    notes: null as string | null,
    published_at: null,
    url: '/',
    signed: true,
};
const security = { problems: [HOLE], closed_by: 'v0.1.2', gone: false };
const updates = {
    release,
    security: null as typeof security | null,
    checked_at: null,
    check_error: null,
    check_daily: true,
    updater_installed: true,
    last: null,
};

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
});

const text = () => document.body.textContent;
function notice(more: Partial<typeof security & { later: boolean; looks: boolean }> | null, version = 'v0.1.2') {
    page.props = { panel_release: { version, security: more && { ...security, later: false, looks: true, ...more } } };
    act(() => root.render(<PanelReleaseNotice />));
}
function card(more: Partial<typeof updates>) {
    page.props = { panel_version: '0.1.0' };
    act(() => root.render(<NewReleaseCard updates={{ ...updates, ...more }} failed={false} />));
}

it('says what is wrong, what to do and the command', () => {
    notice({});
    expect(document.querySelector('[role=alert]')).not.toBeNull();
    for (const part of ['Update Sokmo now: v0.1.2 closes a security problem.', HOLE, COMMAND]) {
        expect(text()).toContain(part);
    }
    expect(text()).not.toContain('Dismiss');
    expect(text()).not.toContain('signature');
});

it('names three problems and counts the rest', () => {
    notice({ problems: ['One.', 'Two.', 'Three.', 'Four.', 'Five.'] });
    expect(text()).toContain('closes 5 security problems');
    expect(text()).toContain('Three.');
    expect(text()).not.toContain('Four.');
    expect(text()).toContain('And 2 more.');
});

it('names the version that was checked, not a newer one', () => {
    notice({}, 'v0.1.3');
    expect(text()).toContain('v0.1.2 closes a security problem.');
    expect(text()).toContain('v0.1.3 is out too, but its signature is not checked yet.');
    card({ release: { ...release, version: 'v0.1.3', signed: false }, security });
    expect(text()).toContain('v0.1.2 closes a security problem');
    expect(text()).toContain('v0.1.3 is out too, but its signature is not checked yet.');
    expect(text()).not.toContain('can’t say');
});

it('keeps the warning without a way that cannot help when the release is gone', () => {
    notice({ gone: true });
    expect(text()).toContain('This panel has a security problem.');
    expect(text()).toContain('GitHub does not show v0.1.2 any more.');
    expect(text()).toContain('Sokmo looks again by itself.');
    expect(text()).toContain('Check now');
    for (const useless of ['Update Sokmo', COMMAND]) expect(text()).not.toContain(useless);

    notice({ gone: true, looks: false });
    expect(text()).not.toContain('by itself');
    act(() => root.render(<ReleaseGoneCard security={{ ...security, gone: true }} looks={false} />));
    expect(text()).toContain('Press Check now');
    expect(document.querySelector('button')).toBeNull();
    expect(text()).not.toContain(COMMAND);
});

it('waits until tomorrow when somebody asked for that, and looks again while the page stays open', () => {
    notice({ later: true });
    expect(text()).toBe('');
    expect(poll).toHaveBeenCalledWith(300_000, ['panel_release']);
});

it('shows a normal release as before', () => {
    notice(null);
    expect(text()).toContain('Sokmo v0.1.2 is ready.');
    expect(text()).toContain('Dismiss');
    expect(text()).not.toContain('security');
});

it('has the command on the card of a security release only', () => {
    card({ security });
    expect(text()).toContain(HOLE);
    expect(text()).toContain(COMMAND);
    card({});
    expect(text()).toContain('Sokmo v0.1.2 is ready');
    expect(text()).not.toContain(COMMAND);
    expect(text()).not.toContain('signature');
});

it('has only the problems and the command in red', () => {
    card({ security, release: { ...release, notes: '- Faster lists' } });
    const red = document.querySelector('.bg-danger-muted')!.textContent;
    for (const part of [HOLE, COMMAND, 'Update now']) expect(red).toContain(part);
    for (const part of ['Faster lists', 'See it on GitHub']) {
        expect(red).not.toContain(part);
        expect(text()).toContain(part);
    }
});

it('still offers a release whose signature was not checked, and says who tries again', () => {
    card({ release: { ...release, signed: false } });
    expect(text()).toContain('Sokmo v0.1.2 is ready');
    expect(text()).toContain('couldn’t check the signature');
    expect(text()).toContain('It tries again by itself.');
    expect(text()).toContain('Update now');
    card({ release: { ...release, signed: false }, check_daily: false });
    expect(text()).toContain('Press Check now to try again.');
    expect(text()).not.toContain('by itself');
});
