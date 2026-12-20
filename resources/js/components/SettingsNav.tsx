import { Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import type { IconName } from '@/lib/status';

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
    {
        label: 'GitHub',
        href: '/settings/github',
        icon: 'github',
        keywords: 'github app webhook repositories install',
    },
    {
        label: 'Security',
        href: '/settings/security',
        icon: 'firewall',
        keywords: 'two-factor 2fa totp recovery codes',
    },
    {
        label: 'SSH keys',
        href: '/settings/ssh-keys',
        icon: 'ssh-key',
        keywords: 'ssh public key developer access login terminal',
    },
    ...(hasNotifications
        ? [
              {
                  label: 'Notifications',
                  href: '/settings/notifications',
                  icon: 'bell' as const,
                  keywords: 'alerts email slack discord webhook notify',
              },
          ]
        : []),
];

/**
 * The tabs above every settings page, below 1024px only, as E's phone tabs:
 * soft pills, the current one in the green accent tint. On desktop the sidebar's
 * Settings group already lists the same pages. No prefetch: showing the
 * GitHub page makes a new one-time state for its form, so a prefetch would
 * break it.
 */
export function SettingsNav() {
    const path = usePage().url.split('?')[0];
    return (
        <nav aria-label="Settings" className="-mt-2 lg:hidden">
            <ul className="-mx-1 flex gap-1 overflow-x-auto px-1 py-0.5 [scrollbar-width:none]">
                {settingsPages.map((item) => {
                    const current = path === item.href;
                    return (
                        <li key={item.href} className="shrink-0">
                            <Link
                                href={item.href}
                                aria-current={current ? 'page' : undefined}
                                className={cn(
                                    'flex h-8 items-center gap-[7px] rounded-md px-2.5 text-[12.5px] transition-colors duration-[120ms] pointer-coarse:h-9',
                                    current
                                        ? 'bg-accent-muted font-medium text-fg'
                                        : 'text-fg-2 hover:bg-hover hover:text-fg',
                                )}
                            >
                                <Icon name={item.icon} size={16} className={current ? 'text-accent-fg' : 'text-fg-2'} />
                                {item.label}
                            </Link>
                        </li>
                    );
                })}
            </ul>
        </nav>
    );
}

export type ChipTone = 'ok' | 'warn' | 'bad' | 'info' | 'muted';

const chipTone: Record<ChipTone, string> = {
    ok: 'bg-success-muted text-success-fg',
    warn: 'bg-attention-muted text-attention-fg',
    bad: 'bg-danger-muted text-danger-fg',
    info: 'bg-info-muted text-info-fg',
    muted: 'bg-raised text-fg-muted',
};

/** E's status pill for settings rows: a dot and a mono word on a soft fill ("connected", "off"). */
export function StatusChip({ tone, children, className }: { tone: ChipTone; children: ReactNode; className?: string }) {
    return (
        <span
            className={cn(
                'inline-flex h-[22px] shrink-0 items-center gap-1.5 rounded-full px-2 font-mono text-[11px] font-medium tracking-[0.02em] whitespace-nowrap',
                chipTone[tone],
                className,
            )}
        >
            <i aria-hidden="true" className="size-1.5 rounded-full bg-current" />
            {children}
        </span>
    );
}
