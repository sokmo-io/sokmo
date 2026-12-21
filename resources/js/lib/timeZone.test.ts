import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import { watchTimeZone } from './timeZone';

const { navigate, reload } = vi.hoisted(() => ({ navigate: vi.fn(), reload: vi.fn() }));
vi.mock('@inertiajs/react', () => ({
    router: {
        on: (_event: string, handler: () => void) => navigate.mockImplementation(handler),
        reload,
    },
}));

function visit(component: string) {
    navigate({ detail: { page: { component } } });
}

beforeEach(() => {
    vi.stubGlobal('window', new EventTarget());
    vi.stubGlobal('location', { protocol: 'https:' });
    vi.stubGlobal('document', { cookie: '' });
    vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions').mockReturnValue({
        ...new Intl.DateTimeFormat().resolvedOptions(),
        timeZone: 'Asia/Kuala_Lumpur',
    });
    watchTimeZone();
});

afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.clearAllMocks();
});

it('refreshes the overview once after storing the browser zone', () => {
    visit('Overview');
    expect(document.cookie).toBe('sokmo_timezone=Asia%2FKuala_Lumpur; Path=/; Max-Age=31536000; SameSite=Lax; Secure');
    visit('Overview');
    window.dispatchEvent(new Event('focus'));
    expect(reload).toHaveBeenCalledExactlyOnceWith({ only: ['summary', 'deploys_per_day'] });
});

it.each([
    ['Audit/Index', 'activity'],
    ['Agents/Index', 'tokens'],
])('refreshes only the affected props on %s when the zone changes', (page, prop) => {
    vi.stubGlobal('location', { protocol: 'http:' });
    document.cookie = 'other=value; sokmo_timezone=America%2FNew_York';
    visit(page);
    expect(document.cookie).not.toContain('Secure');
    visit(page);
    expect(reload).toHaveBeenCalledExactlyOnceWith({ only: [prop] });
});

it('leaves UTC uptime alone', () => {
    visit('Sites/Show');
    expect(reload).not.toHaveBeenCalled();
});

it('does not reload when cookies are blocked', () => {
    vi.stubGlobal('document', {
        get cookie() {
            return '';
        },
        set cookie(_value: string) {},
    });
    visit('Overview');
    window.dispatchEvent(new Event('focus'));
    expect(reload).not.toHaveBeenCalled();
});
