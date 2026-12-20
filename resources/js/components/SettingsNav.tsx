import { Link, router, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import type { IconName } from '@/lib/status';

import { Icon } from './Icon';

export interface SettingsPage {
    label: string;
    href: string;
    icon: IconName;
    keywords: string;
}

export const settingsPages: SettingsPage[] = [
    { label: 'Profile', href: '/settings/profile', icon: 'user', keywords: 'account email name' },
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
    { label: 'Team', href: '/settings/team', icon: 'team', keywords: 'members roles' },
    {
        label: 'Notifications',
        href: '/settings/notifications',
        icon: 'bell',
        keywords: 'alerts email slack discord webhook notify',
    },
    { label: 'GitHub', href: '/settings/github', icon: 'github', keywords: 'github app webhook repositories install' },
    { label: 'Agents', href: '/agents', icon: 'agent', keywords: 'tokens mcp' },
    { label: 'About', href: '/settings/about', icon: 'book', keywords: 'panel version credits licenses' },
];

export function useSettingsPages() {
    const { manage } = usePermissions();
    return settingsPages.filter((page) => manage || page.href !== '/settings/github');
}

export function SettingsNav() {
    const available = useSettingsPages();
    const path = usePage().url.split('?')[0];
    return (
        <nav aria-label="Settings" className="-mt-2">
            <select
                aria-label="Settings section"
                className="h-11 w-full rounded-md border border-line-strong bg-panel px-3 text-ui text-fg sm:hidden"
                value={path}
                onChange={(event) => router.visit(event.target.value)}
            >
                {available.map((item) => (
                    <option key={item.href} value={item.href}>
                        {item.label}
                    </option>
                ))}
            </select>
            <ul className="-mx-1 hidden sm:flex flex-wrap gap-1 px-1 py-0.5">
                {available.map((item) => {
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
