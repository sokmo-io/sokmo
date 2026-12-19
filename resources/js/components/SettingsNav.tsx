import { Link, usePage } from '@inertiajs/react';

import { cn } from '@/lib/cn';
import type { IconName } from '@/lib/oyen';

import { Icon } from './Icon';

export interface SettingsPage {
    label: string;
    href: string;
    icon: IconName;
    keywords: string;
}

/*
 * Notifications is linked only once its page exists, so the sidebar, these
 * tabs and Cmd+K never point at a 404 while the backend is still adding it.
 * The glob is resolved at build time and loads nothing by itself.
 */
const settingsModules = import.meta.glob('../pages/Settings/*.tsx');
const hasNotifications = '../pages/Settings/Notifications.tsx' in settingsModules;

export const settingsPages: SettingsPage[] = [
    { label: 'GitHub', href: '/settings/github', icon: 'github', keywords: 'github app webhook repositories install' },
    { label: 'Security', href: '/settings/security', icon: 'firewall', keywords: 'two-factor 2fa totp recovery codes' },
    ...(hasNotifications
        ? [
              {
                  label: 'Notifications',
                  href: '/settings/notifications',
                  icon: 'toast-success' as const,
                  keywords: 'alerts email slack discord webhook notify',
              },
          ]
        : []),
];

/**
 * The tabs above every settings page, below 1024px only, as Primer's
 * UnderlineNav: on desktop the sidebar's Settings group already lists the
 * same pages. No prefetch: showing the GitHub page makes a new one-time
 * state for its form, so a prefetch would break it.
 */
export function SettingsNav() {
    const path = usePage().url.split('?')[0];
    return (
        <nav aria-label="Settings" className="-mt-2 border-b border-line-muted lg:hidden">
            <ul className="-mb-px flex gap-1 overflow-x-auto">
                {settingsPages.map((item) => {
                    const current = path === item.href;
                    return (
                        <li key={item.href} className="shrink-0">
                            <Link
                                href={item.href}
                                aria-current={current ? 'page' : undefined}
                                className={cn(
                                    'focus-inset relative flex h-10 items-center gap-2 px-2 text-sm text-fg-muted after:absolute after:inset-x-1 after:bottom-0 after:h-0.5 after:rounded-full hover:text-fg',
                                    current ? 'font-semibold text-fg after:bg-accent' : 'hover:after:bg-line',
                                )}
                            >
                                <Icon name={item.icon} size={16} />
                                {item.label}
                            </Link>
                        </li>
                    );
                })}
            </ul>
        </nav>
    );
}
