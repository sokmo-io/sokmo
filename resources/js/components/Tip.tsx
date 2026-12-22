import { cloneElement, useEffect, useId, useRef, useState, type HTMLAttributes, type ReactElement } from 'react';
import { createPortal } from 'react-dom';

import { growFrom, useSurface } from '@/hooks/useSurface';

import { Tooltip } from './Tooltip';

const gap = 8;

function position(tip: HTMLElement, target: HTMLElement) {
    const box = target.getBoundingClientRect();
    const above = box.top - gap - tip.offsetHeight;
    const below = above < gap;
    const middle = box.left + (box.width - tip.offsetWidth) / 2;
    const left = Math.max(gap, Math.min(middle, window.innerWidth - tip.offsetWidth - gap));
    const top = Math.max(gap, Math.min(below ? box.bottom + gap : above, window.innerHeight - tip.offsetHeight - gap));
    tip.style.left = `${left}px`;
    tip.style.top = `${top}px`;
    growFrom(tip, box, left, top);
}

interface TipProps {
    text: string;
    children: ReactElement<HTMLAttributes<HTMLElement> & { disabled?: boolean }>;
}

/** One trigger. Custom components must pass the event and ARIA props to their control. */
export function Tip({ text, children }: TipProps) {
    const id = useId();
    const [open, setOpen] = useState<{ target: HTMLElement; focus: boolean } | null>(null);
    const tip = useRef<HTMLDivElement>(null);

    useEffect(() => {
        if (!open) return;
        // A stepper reaching its limit swaps the button for its disabled wrapper.
        if (!open.target.isConnected) {
            setOpen(null);
            return;
        }
        const hide = () => setOpen(null);
        const escape = (event: KeyboardEvent) => {
            if (event.key === 'Escape') {
                event.preventDefault();
                event.stopPropagation();
                hide();
            }
        };
        // Its trigger moves away under it, so it does not stay for the exit.
        const drop = () => {
            tip.current?.style.setProperty('transition', 'none');
            hide();
        };
        window.addEventListener('keydown', escape, true);
        window.addEventListener('scroll', drop, true);
        window.addEventListener('resize', drop);
        return () => {
            window.removeEventListener('keydown', escape, true);
            window.removeEventListener('scroll', drop, true);
            window.removeEventListener('resize', drop);
        };
    }, [open, children.props.disabled]);

    // Native disabled buttons neither focus nor reliably receive pointer events.
    const trigger = children.props.disabled ? (
        <span
            className="inline-flex shrink-0 [&>button]:pointer-events-none"
            role="group"
            aria-disabled="true"
            aria-label={children.props['aria-label']}
        >
            {children}
        </span>
    ) : (
        children
    );
    const surface = useSurface(
        tip,
        open &&
            createPortal(
                <Tooltip
                    id={id}
                    focus={open.focus}
                    ref={(node) => {
                        tip.current = node;
                        if (node) position(node, open.target);
                    }}
                    className="ui-tip w-max max-h-[calc(100dvh-16px)] max-w-[min(18rem,100vw-16px)] overflow-hidden whitespace-normal [overflow-wrap:anywhere]"
                >
                    {text}
                </Tooltip>,
                open.target.closest('dialog') ?? document.body,
            ),
    );
    const props = trigger.props;
    const describedBy = props['aria-describedby'];
    return (
        <>
            {cloneElement<HTMLAttributes<HTMLElement>>(trigger, {
                tabIndex: props.tabIndex ?? 0,
                'aria-describedby': open ? [describedBy, id].filter(Boolean).join(' ') : describedBy,
                onPointerEnter(event) {
                    props.onPointerEnter?.(event);
                    if (
                        !open &&
                        event.pointerType !== 'touch' &&
                        window.matchMedia('(hover: hover) and (pointer: fine)').matches
                    ) {
                        setOpen({ target: event.currentTarget, focus: false });
                    }
                },
                onPointerLeave(event) {
                    props.onPointerLeave?.(event);
                    setOpen(null);
                },
                onFocus(event) {
                    props.onFocus?.(event);
                    if (document.documentElement.dataset.input !== 'pointer') {
                        setOpen({ target: event.currentTarget, focus: true });
                    }
                },
                onBlur(event) {
                    props.onBlur?.(event);
                    setOpen(null);
                },
            })}
            {surface}
        </>
    );
}
