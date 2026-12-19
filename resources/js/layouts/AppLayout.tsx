import { Link, router, usePage } from '@inertiajs/react';
import { useCallback, useEffect, useRef, useState, type ReactNode, type RefObject } from 'react';

import { Menu, Search } from 'lucide-react';

import { AppSidebar } from '@/components/AppSidebar';
import { CommandPalette, openPalette } from '@/components/CommandPalette';
import { OyenHead } from '@/components/OyenHead';
import { ToastViewport } from '@/components/Toast';
import { useSidebarCollapsed } from '@/hooks/useSidebarCollapsed';
import { cn } from '@/lib/cn';
import { trapTab } from '@/lib/focus';

const DESKTOP = '(min-width: 1024px)';

/** True when a key press is meant for a text field, not for a shortcut. */
function isTyping(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) {
        return false;
    }
    return target.isContentEditable || target.closest('input, textarea, select, [contenteditable="true"]') !== null;
}

/**
 * The panel's frame. From 1024px: a quiet sidebar on the left that folds to
 * an icon rail (button or `[`, remembered per browser). Below that: a top bar
 * whose Menu button opens the same navigation as a drawer. Then the page,
 * toasts and Cmd/Ctrl+K.
 */
export default function AppLayout({ children }: { children: ReactNode }) {
    const [collapsed, setCollapsed] = useSidebarCollapsed();
    const [drawerOpen, setDrawerOpen] = useState(false);
    const menuButton = useRef<HTMLButtonElement>(null);
    // Focus goes back to the Menu button by hand: Safari doesn't focus a
    // clicked button, so the dialog's own restore would land on <body>.
    const closeDrawer = useCallback(() => setDrawerOpen(false), []);
    const wasOpen = useRef(false);
    useEffect(() => {
        if (wasOpen.current && !drawerOpen) {
            menuButton.current?.focus({ preventScroll: true });
        }
        wasOpen.current = drawerOpen;
    }, [drawerOpen]);

    // `[` folds and unfolds the sidebar, unless the key is meant for a field
    // or a dialog (the palette, a confirm) is open. No animation: it is a
    // keyboard shortcut, and it should feel instant.
    useEffect(() => {
        const onKey = (event: KeyboardEvent) => {
            if (
                event.key !== '[' ||
                event.metaKey ||
                event.ctrlKey ||
                event.altKey ||
                event.defaultPrevented ||
                isTyping(event.target) ||
                document.querySelector('dialog[open]') ||
                !window.matchMedia(DESKTOP).matches
            ) {
                return;
            }
            event.preventDefault();
            setCollapsed(!collapsed);
        };
        window.addEventListener('keydown', onKey);
        return () => window.removeEventListener('keydown', onKey);
    }, [collapsed, setCollapsed]);

    return (
        <div className="min-h-dvh lg:flex">
            <a
                href="#main"
                className="fixed top-2 left-2 z-50 -translate-y-24 rounded-md border border-line bg-overlay px-3 py-2 text-sm font-medium shadow-overlay focus:translate-y-0"
            >
                Skip to content
            </a>

            {/* Desktop sidebar */}
            <aside
                aria-label="Sidebar"
                className={cn(
                    'relative z-20 hidden shrink-0 border-r border-line-muted bg-subtle lg:block',
                    collapsed ? 'w-[52px]' : 'w-[256px]',
                )}
            >
                <div className="sticky top-0 h-dvh">
                    <AppSidebar variant="sidebar" rail={collapsed} onToggleRail={() => setCollapsed(!collapsed)} />
                </div>
            </aside>

            <div className="flex min-w-0 flex-1 flex-col">
                <MobileBar drawerOpen={drawerOpen} onOpen={() => setDrawerOpen(true)} menuButton={menuButton} />

                <main
                    id="main"
                    tabIndex={-1}
                    className="relative mx-auto flex w-full max-w-[1200px] flex-col gap-6 px-4 pt-5 pb-16 outline-none sm:px-6 sm:pt-6 lg:px-8 lg:pt-7"
                >
                    {children}
                </main>
            </div>

            <Drawer open={drawerOpen} onClose={closeDrawer} />
            <ToastViewport />
            <CommandPalette />
        </div>
    );
}

/** Phones and tablets: Oyen, search and the Menu button. */
function MobileBar({
    drawerOpen,
    onOpen,
    menuButton,
}: {
    drawerOpen: boolean;
    onOpen: () => void;
    menuButton: RefObject<HTMLButtonElement | null>;
}) {
    const mood = usePage().props.oyen?.mood ?? 'sleepy';
    return (
        <header className="sticky top-0 z-30 flex h-14 items-center gap-1 border-b border-line-muted bg-canvas/90 px-2 backdrop-blur-md sm:px-4 lg:hidden">
            <button
                ref={menuButton}
                type="button"
                onClick={onOpen}
                aria-haspopup="dialog"
                aria-expanded={drawerOpen}
                aria-label="Menu"
                className="grid size-10 place-items-center rounded-md text-fg-muted hover:bg-hover hover:text-fg"
            >
                <Menu size={18} strokeWidth={1.75} aria-hidden="true" />
            </button>
            <Link href="/" className="flex h-10 items-center gap-2 rounded-md px-1.5" aria-label="Sokmo, overview">
                <OyenHead size={22} alert={mood === 'shocked'} />
                <span className="text-[15px] font-semibold tracking-[-0.01em]">sokmo</span>
            </Link>
            <button
                type="button"
                onClick={() => openPalette()}
                aria-label="Search"
                aria-keyshortcuts="Meta+K Control+K"
                className="ml-auto grid size-10 place-items-center rounded-md text-fg-muted hover:bg-hover hover:text-fg"
            >
                <Search size={18} strokeWidth={1.75} aria-hidden="true" />
            </button>
        </header>
    );
}

/**
 * The navigation as a modal drawer from the left. A native <dialog> makes the
 * page behind it inert and handles Escape; Tab wraps inside it. It closes on
 * any visit, on a click on the dimmed page, and when the window grows into
 * the desktop layout. Closing hands focus back to the Menu button.
 */
function Drawer({ open, onClose }: { open: boolean; onClose: () => void }) {
    const ref = useRef<HTMLDialogElement>(null);

    useEffect(() => {
        const dialog = ref.current;
        if (!dialog) {
            return;
        }
        if (open && !dialog.open) {
            dialog.showModal();
            // Start on Close rather than the first link, so opening the menu
            // doesn't land on (and prefetch) a page by accident.
            dialog.querySelector<HTMLElement>('[data-autofocus]')?.focus();
        } else if (!open && dialog.open) {
            dialog.close();
        }
    }, [open]);

    useEffect(() => router.on('start', () => onClose()), [onClose]);

    useEffect(() => {
        const media = window.matchMedia(DESKTOP);
        const onChange = () => media.matches && onClose();
        media.addEventListener('change', onChange);
        return () => media.removeEventListener('change', onChange);
    }, [onClose]);

    return (
        <dialog
            ref={ref}
            aria-label="Menu"
            className="ui-drawer bg-subtle text-fg shadow-overlay"
            onClose={onClose}
            onKeyDown={(event) => trapTab(event, ref.current)}
            onClick={(event) => {
                // The dialog box itself is only hit outside the panel: the dimmed page.
                if (event.target === ref.current) {
                    onClose();
                }
            }}
        >
            <div className="h-full overflow-hidden border-r border-line">
                <AppSidebar variant="drawer" onClose={onClose} />
            </div>
        </dialog>
    );
}
