import { Link, usePage } from '@inertiajs/react';

import { cn } from '@/lib/cn';
import { SignOut, ThemePicker } from './AccountMenu';
import { useHints } from './AppSidebar';
import { isCurrent, mainTabs, menu } from './navigation';
import { ShowFirstRun } from './FirstRun';
import { Icon } from './Icon';
import { Menu } from './icons';
import { useMenuColours } from './MenuColours';
import { MobileMenu, useMobileMenu } from './MobileMenu';
import { settingsPages } from './SettingsNav';
import { TeamSwitcher } from './TeamSwitcher';

const tabClass =
    'flex flex-col items-center justify-center gap-1 text-[11px] leading-none whitespace-nowrap text-fg-muted aria-[current=page]:font-semibold aria-[current=page]:text-accent-fg aria-expanded:text-accent-fg';

export function MobileNavigation() {
    const {
        url,
        props: { auth },
    } = usePage();
    const [path] = url.split(/[?#]/);
    const active = mainTabs.find((tab) => isCurrent(tab, path));
    const { hints } = useHints();
    const { trigger, open, close } = useMobileMenu();
    const rest = menu.filter((link) => !mainTabs.includes(link) && link.href !== settingsPages[0].href);
    const groups = [
        { label: null, links: rest },
        { label: 'Settings', links: settingsPages.map((page) => ({ ...page, match: [page.href] })) },
    ];
    const user = auth?.user;
    const colours = useMenuColours();

    return (
        <>
            <nav
                aria-label="Sections"
                {...colours.props}
                className={cn(
                    'mobile-tabs fixed inset-x-0 bottom-0 z-40 grid grid-cols-5 border-t border-line backdrop-blur-md lg:hidden',
                    colours.own ? 'own-colours bg-menu' : 'bg-panel/95',
                )}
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
                                <Icon name={tab.icon} size={20} />
                                {hint && (
                                    <span
                                        aria-hidden="true"
                                        className={cn(
                                            'absolute -top-1 -right-2 size-2 rounded-full ring-2',
                                            colours.own ? 'ring-menu' : 'ring-panel',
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
                    <Menu size={20} />
                    More
                </button>
            </nav>
            <MobileMenu open={open} onClose={close} title="More">
                <TeamSwitcher rail={false} />
                <nav aria-label="More sections" className="flex flex-col gap-2 text-sm">
                    {groups.map(({ label, links }) => (
                        <div key={label} className="border-t border-line pt-3 first:border-0 first:pt-0">
                            {label && (
                                <h3 id={`more-${label}`} className="lbl px-2 pb-1">
                                    {label}
                                </h3>
                            )}
                            <ul
                                aria-labelledby={label ? `more-${label}` : undefined}
                                className="grid grid-cols-2 gap-x-2"
                            >
                                {links.map((link) => (
                                    <li key={link.href}>
                                        <Link
                                            href={link.href}
                                            aria-current={isCurrent(link, path) ? 'page' : undefined}
                                            className="flex items-center gap-2 rounded-md px-2 aria-[current=page]:bg-accent-muted aria-[current=page]:text-accent-fg"
                                        >
                                            <Icon name={link.icon} />
                                            {link.label}
                                        </Link>
                                    </li>
                                ))}
                            </ul>
                        </div>
                    ))}
                </nav>
                <ShowFirstRun onShown={close} className="border-t border-line px-2 pt-3" />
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
