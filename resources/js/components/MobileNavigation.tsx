import { Link, usePage } from '@inertiajs/react';

import { cn } from '@/lib/cn';
import { SignOut, ThemePicker } from './AccountMenu';
import { isCurrent, mainTabs, useHints } from './AppSidebar';
import { Icon } from './Icon';
import { Menu } from './icons';
import { MobileMenu, useMobileMenu } from './MobileMenu';
import { useSettingsPages } from './SettingsNav';
import { TeamSwitcher } from './TeamSwitcher';

const tabClass =
    'flex flex-col items-center justify-center gap-1 text-[11px] leading-none text-fg-muted aria-[current=page]:font-semibold aria-[current=page]:text-accent-fg aria-expanded:text-accent-fg';

export function MobileNavigation() {
    const {
        url,
        props: { auth },
    } = usePage();
    const [path, query = ''] = url.split('#')[0].split('?');
    const active = mainTabs.find((tab) => isCurrent(tab, path, query));
    const { hints } = useHints();
    const { trigger, open, close } = useMobileMenu();
    const pages = useSettingsPages();
    const user = auth?.user;

    return (
        <>
            <nav
                aria-label="Sections"
                className="mobile-tabs fixed inset-x-0 bottom-0 z-40 grid grid-cols-5 border-t border-line bg-panel/95 backdrop-blur-md lg:hidden"
            >
                {mainTabs.map((tab) => {
                    const hint = tab.hint && hints[tab.hint];
                    return (
                        <Link
                            key={tab.href}
                            href={tab.href}
                            aria-current={active === tab ? 'page' : undefined}
                            aria-label={hint ? `${tab.label}, ${hint.spoken}` : undefined}
                            className={tabClass}
                        >
                            <span className="relative">
                                <Icon name={tab.icon} size={19} />
                                {hint && (
                                    <span
                                        aria-hidden="true"
                                        className={cn(
                                            'absolute -top-1 -right-2 size-2 rounded-full ring-2 ring-panel',
                                            hint.tone === 'bad'
                                                ? 'bg-danger-fg'
                                                : hint.tone === 'info'
                                                  ? 'bg-info-fg'
                                                  : 'bg-attention-fg',
                                        )}
                                    />
                                )}
                            </span>
                            {tab.label}
                        </Link>
                    );
                })}
                <button type="button" {...trigger} aria-current={!active ? 'page' : undefined} className={tabClass}>
                    <Menu size={19} />
                    More
                </button>
            </nav>
            <MobileMenu open={open} onClose={close} title="More">
                <TeamSwitcher rail={false} />
                <nav aria-label="More sections" className="grid grid-cols-2 gap-x-2 text-sm">
                    <Link
                        className="col-span-2 flex items-center gap-2 rounded-md px-2"
                        href="/audit"
                        aria-current={path === '/audit' && !active ? 'page' : undefined}
                    >
                        <Icon name="diary" />
                        Diary
                    </Link>
                    <h3 className="lbl col-span-2 mt-1 border-t border-line px-2 pt-3">Settings</h3>
                    {pages.map((page) => (
                        <Link
                            key={page.href}
                            href={page.href}
                            aria-current={path === page.href ? 'page' : undefined}
                            className="flex items-center gap-2 rounded-md px-2 aria-[current=page]:bg-accent-muted aria-[current=page]:text-accent-fg"
                        >
                            <Icon name={page.icon} />
                            {page.label}
                        </Link>
                    ))}
                </nav>
                <div className="border-t border-line pt-1 text-sm">
                    <div className="px-2 py-3">
                        <ThemePicker />
                    </div>
                    {user && (
                        <>
                            <Link className="flex flex-col justify-center px-2" href="/settings/profile">
                                <span className="font-medium">{user.name}</span>
                                <span className="text-xs text-fg-muted">{user.email}</span>
                            </Link>
                            <SignOut />
                        </>
                    )}
                </div>
            </MobileMenu>
        </>
    );
}
