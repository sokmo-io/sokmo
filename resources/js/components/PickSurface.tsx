import { Fragment, useEffect, useLayoutEffect, useRef, type ReactNode, type RefObject } from 'react';

import { growFrom, useSurface } from '@/hooks/useSurface';
import { cn } from '@/lib/cn';

import { Dialog } from './Dialog';

/** How a list of choices is open: a sheet from the bottom of a phone, or a menu under its button. */
export type PickOpen = 'sheet' | 'menu' | null;

export const openPicker = (): PickOpen => (window.matchMedia('(width < 1024px)').matches ? 'sheet' : 'menu');

/** With more choices than this, the list gets a search. */
export const FEW = 7;

/** Kept free between the menu, its button and the edge of the screen. */
const GAP = 4;
const EDGE = 8;
const WIDTH = { min: 220, max: 420 };
/** A menu of places, whose names are cut to fit, so that the longest one does not decide the width. */
const PLACES = 272;

/** Under the button, or over it when there is more room. */
function place(menu: HTMLElement, trigger: HTMLElement, places: boolean, search: boolean): void {
    const box = trigger.getBoundingClientRect();
    // As wide as its button, and wider only when a name needs it. A search needs room to type.
    const widest = Math.min(Math.max(box.width, WIDTH.max), window.innerWidth - 2 * EDGE);
    const least = places ? PLACES : Math.max(box.width, search ? WIDTH.min : 0);
    menu.style.maxWidth = `${places ? Math.min(PLACES, widest) : widest}px`;
    menu.style.minWidth = `${Math.min(least, widest)}px`;
    const below = window.innerHeight - box.bottom - GAP - EDGE;
    const above = box.top - GAP - EDGE;
    const up = menu.offsetHeight > below && above > below;
    menu.style.maxHeight = `${up ? above : below}px`;
    menu.style.top = up ? 'auto' : `${box.bottom + GAP}px`;
    menu.style.bottom = up ? `${window.innerHeight - box.top + GAP}px` : 'auto';
    const left = keep(menu, trigger, up);
    growFrom(menu, box, left, up ? box.top - GAP - menu.offsetHeight : box.bottom + GAP);
}

/** A search makes the list shorter. The menu keeps its size, so nothing moves while someone types. */
function keep(menu: HTMLElement, trigger: HTMLElement, up: boolean): number {
    menu.style.minWidth = `${menu.offsetWidth}px`;
    if (up) menu.style.minHeight = `${menu.offsetHeight}px`;
    const box = trigger.getBoundingClientRect();
    const width = menu.offsetWidth;
    // It starts where its button starts. When it would stick out of the card, it ends where its button ends.
    const card = trigger.closest('section, dialog')?.getBoundingClientRect().right ?? window.innerWidth;
    const start = box.left + width > Math.min(card, window.innerWidth - EDGE) ? box.right - width : box.left;
    const left = Math.max(EDGE, Math.min(start, window.innerWidth - width - EDGE));
    menu.style.left = `${left}px`;
    return left;
}

interface PickSurfaceProps {
    open: PickOpen;
    title: string;
    /** A list with a search keeps its height while it gets shorter, so the search stays where it is. */
    tall: boolean;
    /** The rows are sites or servers. The menu has one width for all of them. */
    places?: boolean;
    trigger: RefObject<HTMLElement | null>;
    onClose: () => void;
    children: ReactNode;
}

/** Shows a list of choices. The menu is in the top layer, so no dialog, card or table cuts it off. */
export function PickSurface({ open, title, tall, places = false, trigger, onClose, children }: PickSurfaceProps) {
    const menuRef = useRef<HTMLDivElement>(null);
    const menu = open === 'menu';
    /** Once a sheet has been open, it stays in the page, so that it can slide back out. */
    const hadSheet = useRef(false);
    if (open === 'sheet') hadSheet.current = true;
    /** Counts the times it opened: each time the list starts fresh, also when the last one is still leaving. */
    const times = useRef(0);
    const wasOpen = useRef(false);
    if (open && !wasOpen.current) times.current += 1;
    wasOpen.current = open !== null;
    const list = <Fragment key={times.current}>{children}</Fragment>;

    useLayoutEffect(() => {
        if (!menu || !menuRef.current || !trigger.current) return;
        const element = menuRef.current;
        const button = trigger.current;
        element.showPopover?.();
        place(element, button, places, tall);
        // The choices can come after it opened.
        const observer = new ResizeObserver(() => keep(element, button, element.style.top === 'auto'));
        observer.observe(element);
        // From the first letter on, a longer name among the matches does not widen it either.
        const type = () => (element.style.maxWidth = `${element.offsetWidth}px`);
        element.addEventListener('input', type);
        return () => {
            observer.disconnect();
            element.removeEventListener('input', type);
        };
    }, [menu, places, tall, trigger]);

    const close = useRef(onClose);
    close.current = onClose;
    useEffect(() => {
        if (!menu) return;
        const leave = (event: Event) => {
            const target = event.target as Node;
            if (!menuRef.current?.contains(target) && !trigger.current?.contains(target)) close.current();
        };
        const resize = () => close.current();
        document.addEventListener('pointerdown', leave);
        // The button moves away under it.
        window.addEventListener('scroll', leave, true);
        window.addEventListener('resize', resize);
        return () => {
            document.removeEventListener('pointerdown', leave);
            window.removeEventListener('scroll', leave, true);
            window.removeEventListener('resize', resize);
        };
    }, [menu, trigger]);

    const floating = useSurface(
        menuRef,
        menu && (
            <div
                ref={menuRef}
                popover="manual"
                className="ui-popover fixed inset-auto m-0 flex w-max flex-col overflow-hidden rounded-lg border border-line-strong bg-overlay p-0 text-left font-normal text-fg shadow-[0_8px_24px_-6px_var(--s-shadow-strong)]"
            >
                {list}
            </div>
        ),
    );

    return (
        <>
            {floating}
            {hadSheet.current && (
                <Dialog
                    open={open === 'sheet'}
                    onClose={onClose}
                    title={title}
                    closeButton
                    className={cn('pick-sheet', tall && 'max-lg:h-[85dvh]')}
                >
                    {list}
                </Dialog>
            )}
        </>
    );
}
