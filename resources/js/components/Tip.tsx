import { cloneElement, useEffect, useId, useState, type HTMLAttributes, type ReactElement } from 'react';
import { createPortal } from 'react-dom';

import { Tooltip } from './Tooltip';

const gap = 8;

function position(tip: HTMLElement, target: HTMLElement) {
    const box = target.getBoundingClientRect();
    const above = box.top - gap - tip.offsetHeight;
    const below = above < gap;
    const left = box.left + (box.width - tip.offsetWidth) / 2;
    const top = below ? box.bottom + gap : above;
    tip.style.left = `${Math.max(gap, Math.min(left, window.innerWidth - tip.offsetWidth - gap))}px`;
    tip.style.top = `${Math.max(gap, Math.min(top, window.innerHeight - tip.offsetHeight - gap))}px`;
    tip.style.transformOrigin = below ? 'top center' : 'bottom center';
}

interface TipProps {
    text: string;
    children: ReactElement<HTMLAttributes<HTMLElement> & { disabled?: boolean }>;
}

/** One trigger. Custom components must pass the event and ARIA props to their control. */
export function Tip({ text, children }: TipProps) {
    const id = useId();
    const [open, setOpen] = useState<{ target: HTMLElement; focus: boolean } | null>(null);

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
        window.addEventListener('keydown', escape, true);
        window.addEventListener('scroll', hide, true);
        window.addEventListener('resize', hide);
        return () => {
            window.removeEventListener('keydown', escape, true);
            window.removeEventListener('scroll', hide, true);
            window.removeEventListener('resize', hide);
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
            {open &&
                createPortal(
                    <Tooltip
                        id={id}
                        focus={open.focus}
                        delay={400}
                        ref={(node) => {
                            if (node) position(node, open.target);
                        }}
                        className="ui-tip w-max max-h-[calc(100dvh-16px)] max-w-[min(18rem,100vw-16px)] overflow-hidden whitespace-normal [overflow-wrap:anywhere]"
                    >
                        {text}
                    </Tooltip>,
                    open.target.closest('dialog') ?? document.body,
                )}
        </>
    );
}
