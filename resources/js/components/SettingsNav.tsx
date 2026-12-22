import { Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import type { IconName } from '@/lib/status';

import { Button } from './Button';
import { Icon } from './Icon';
import { Check, ChevronDown } from './icons';
import { MobileMenu, useMobileMenu } from './MobileMenu';

export interface SettingsPage {
    label: string;
    href: string;
    icon: IconName;
    keywords: string;
    requiresManage?: boolean;
}

const settingsGroups: { label: string; pages: SettingsPage[] }[] = [
    {
        label: 'Account',
        pages: [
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
        ],
    },
    {
        label: 'Workspace',
        pages: [
            { label: 'Team', href: '/settings/team', icon: 'team', keywords: 'members roles' },
            {
                label: 'Notifications',
                href: '/settings/notifications',
                icon: 'bell',
                keywords: 'alerts email slack discord webhook notify',
            },
            {
                label: 'Storage',
                href: '/settings/storage',
                icon: 'backup',
                keywords: 's3 bucket object storage backups files endpoint access key',
            },
            {
                label: 'GitHub',
                href: '/settings/github',
                icon: 'github',
                keywords: 'github app webhook repositories install',
                requiresManage: true,
            },
            { label: 'Agents', href: '/agents', icon: 'agent', keywords: 'tokens mcp' },
        ],
    },
    {
        label: 'Panel',
        pages: [{ label: 'About', href: '/settings/about', icon: 'book', keywords: 'panel version credits licenses' }],
    },
];

export const settingsPages = settingsGroups.flatMap((group) => group.pages);

export function settingsPage(url: string) {
    const path = url.split(/[?#]/)[0];
    return settingsPages.find((page) => page.href === path);
}

function useSettingsGroups() {
    const { manage } = usePermissions();
    return settingsGroups
        .map(({ label, pages }) => ({
            label,
            pages: pages.filter((page) => manage || !page.requiresManage),
        }))
        .filter((group) => group.pages.length > 0);
}

export function useSettingsPages() {
    return useSettingsGroups().flatMap((group) => group.pages);
}

export function SettingsNav() {
    const groups = useSettingsGroups();
    const active = settingsPage(usePage().url);
    const { trigger, open, close } = useMobileMenu();
    return (
        <nav
            aria-label="Settings"
            className="min-w-0 lg:sticky lg:top-17 lg:max-h-[calc(100dvh-5.25rem)] lg:overflow-y-auto"
        >
            <Button
                {...trigger}
                variant="default"
                size="lg"
                icon={active?.icon ?? 'settings'}
                aria-label={active ? `Settings section, ${active.label}` : 'Settings section'}
                className="h-11 w-full lg:hidden [&>span]:flex [&>span]:flex-1 [&>span]:items-center [&>span]:justify-between"
            >
                {active?.label ?? 'Settings'}
                <ChevronDown />
            </Button>
            <MobileMenu open={open} onClose={close} title="Settings">
                {groups.map(({ label, pages }) => (
                    <div key={label}>
                        <h3 id={`picker-${label}`} className="lbl mx-2 mb-1.5">
                            {label}
                        </h3>
                        <ul aria-labelledby={`picker-${label}`}>
                            {pages.map((page) => (
                                <li key={page.href}>
                                    <Link
                                        href={page.href}
                                        onClick={close}
                                        aria-current={page === active ? 'page' : undefined}
                                        className="flex h-12 items-center gap-2.5 rounded-md px-2 text-sm hover:bg-hover aria-[current=page]:bg-accent-muted aria-[current=page]:font-medium aria-[current=page]:text-accent-fg"
                                    >
                                        <Icon name={page.icon} />
                                        {page.label}
                                        {page === active && <Check className="ml-auto" />}
                                    </Link>
                                </li>
                            ))}
                        </ul>
                    </div>
                ))}
            </MobileMenu>
            <div className="hidden flex-col gap-5 px-1 pt-2 pb-1 lg:flex">
                {groups.map(({ label, pages }) => (
                    <div key={label}>
                        <h2 id={`settings-${label}`} className="lbl mx-2 mb-1.5">
                            {label}
                        </h2>
                        <ul aria-labelledby={`settings-${label}`} className="flex flex-col gap-px">
                            {pages.map((page) => (
                                <li key={page.href}>
                                    <Link
                                        href={page.href}
                                        aria-current={page === active ? 'page' : undefined}
                                        className={cn(
                                            'flex h-9 items-center gap-2.5 rounded-md px-2 text-[13px] transition-colors duration-[120ms] pointer-coarse:h-11',
                                            page === active
                                                ? 'relative bg-accent-muted font-medium text-fg before:absolute before:inset-y-2 before:-left-1 before:w-0.5 before:rounded-sm before:bg-accent-fg'
                                                : 'text-fg-2 hover:bg-hover hover:text-fg',
                                        )}
                                    >
                                        <Icon
                                            name={page.icon}
                                            className={page === active ? 'text-accent-fg' : 'text-fg-2'}
                                        />
                                        {page.label}
                                    </Link>
                                </li>
                            ))}
                        </ul>
                    </div>
                ))}
            </div>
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
