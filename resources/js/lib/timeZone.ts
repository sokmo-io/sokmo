import { router } from '@inertiajs/react';

const dailyProps: Record<string, string[]> = {
    Overview: ['summary', 'deploys_per_day'],
    'Audit/Index': ['activity'],
    'Agents/Index': ['tokens'],
};

export function watchTimeZone() {
    let component = '';

    function sync() {
        try {
            const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
            if (!zone) return;
            const cookie = `sokmo_timezone=${encodeURIComponent(zone)}`;
            const stored = () => document.cookie.split(/;\s*/).includes(cookie);
            if (stored()) return;

            const secure = location.protocol === 'https:' ? '; Secure' : '';
            document.cookie = `${cookie}; Path=/; Max-Age=31536000; SameSite=Lax${secure}`;
            if (!stored()) return;
        } catch {
            // Browsers can block cookie access entirely.
            return;
        }

        const only = dailyProps[component];
        if (only) router.reload({ only });
    }

    router.on('navigate', ({ detail: { page } }) => {
        component = page.component;
        sync();
    });
    window.addEventListener('focus', sync);
}
