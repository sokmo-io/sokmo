import { useEffect, useRef, useState } from 'react';

import { useReducedMotion } from '@/hooks/useReducedMotion';
import { cn } from '@/lib/cn';

interface OyenHeadProps {
    /** Rendered width in pixels; the height follows the 46:42 ratio. */
    size?: number;
    /** Keep the eyes open (for example while something is failing). */
    alert?: boolean;
    /** Close the eyes on purpose (the login page does this on the password field). */
    eyesClosed?: boolean;
    /** Milliseconds without input before Oyen falls asleep. */
    sleepAfter?: number;
    className?: string;
    /** Leave empty when the head sits next to text that names it. */
    label?: string;
}

const REACH = 2.2;

/**
 * Oyen's vector head. The pupils follow the pointer and the eyes close after
 * a stretch of no input. With reduced motion the pupils stay centred.
 */
export function OyenHead({
    size = 46,
    alert = false,
    eyesClosed = false,
    sleepAfter = 7000,
    className,
    label,
}: OyenHeadProps) {
    const ref = useRef<SVGSVGElement>(null);
    const [look, setLook] = useState({ x: 0, y: 0 });
    const [asleep, setAsleep] = useState(false);
    const reduceMotion = useReducedMotion();

    useEffect(() => {
        let frame = 0;
        let timer = 0;

        const arm = () => {
            window.clearTimeout(timer);
            timer = window.setTimeout(() => setAsleep(true), sleepAfter);
        };

        const wake = () => {
            setAsleep(false);
            arm();
        };

        const onPointer = (event: PointerEvent) => {
            wake();
            if (reduceMotion) {
                return;
            }
            const { clientX, clientY } = event;
            cancelAnimationFrame(frame);
            frame = requestAnimationFrame(() => {
                const box = ref.current?.getBoundingClientRect();
                if (!box) {
                    return;
                }
                const dx = clientX - (box.left + box.width / 2);
                const dy = clientY - (box.top + box.height / 2);
                const length = Math.max(1, Math.hypot(dx, dy));
                setLook({ x: (dx / length) * REACH, y: (dy / length) * REACH });
            });
        };

        arm();
        window.addEventListener('pointermove', onPointer, { passive: true });
        window.addEventListener('pointerdown', wake, { passive: true });
        window.addEventListener('keydown', wake);
        window.addEventListener('scroll', wake, { passive: true });

        return () => {
            window.clearTimeout(timer);
            cancelAnimationFrame(frame);
            window.removeEventListener('pointermove', onPointer);
            window.removeEventListener('pointerdown', wake);
            window.removeEventListener('keydown', wake);
            window.removeEventListener('scroll', wake);
        };
    }, [reduceMotion, sleepAfter]);

    const closed = eyesClosed || (asleep && !alert);
    const pupil = reduceMotion ? { x: 0, y: 0 } : look;

    return (
        <svg
            ref={ref}
            width={size}
            height={Math.round((size * 42) / 46)}
            viewBox="0 0 46 42"
            className={cn('shrink-0', className)}
            role={label ? 'img' : undefined}
            aria-label={label}
            aria-hidden={label ? undefined : true}
            focusable="false"
        >
            <path
                d="M6 18 L5 2 L19 10 Z M40 18 L41 2 L27 10 Z"
                fill="#f28a2e"
                stroke="#2a1e1a"
                strokeWidth="2"
                strokeLinejoin="round"
            />
            <path d="M9 13 L8.5 6 L15 10 Z M37 13 L37.5 6 L31 10 Z" fill="#f4a6a0" />
            <ellipse cx="23" cy="24" rx="18" ry="15.5" fill="#f28a2e" stroke="#2a1e1a" strokeWidth="2" />
            <path d="M20 9.5 v5 M23 9 v6 M26 9.5 v5" stroke="#c2570c" strokeWidth="1.6" strokeLinecap="round" />
            <ellipse cx="23" cy="31" rx="9" ry="6.5" fill="#fff3df" />
            <g style={{ opacity: closed ? 0 : 1, transition: 'opacity 120ms ease-out' }}>
                <circle cx="16" cy="22" r="5" fill="#fffdf7" stroke="#2a1e1a" strokeWidth="1.6" />
                <circle cx="30" cy="22" r="5" fill="#fffdf7" stroke="#2a1e1a" strokeWidth="1.6" />
                <circle cx={16 + pupil.x} cy={22 + pupil.y} r={alert ? 1.8 : 2.4} fill="#2a1e1a" />
                <circle cx={30 + pupil.x} cy={22 + pupil.y} r={alert ? 1.8 : 2.4} fill="#2a1e1a" />
            </g>
            <path
                d="M12 23 q4 3 8 0 M26 23 q4 3 8 0"
                fill="none"
                stroke="#2a1e1a"
                strokeWidth="1.8"
                strokeLinecap="round"
                style={{ opacity: closed ? 1 : 0, transition: 'opacity 120ms ease-out' }}
            />
            <path d="M21.5 28.5 h3 l-1.5 1.8 z" fill="#e57f86" />
            <path
                d="M23 30.3 q-2 2.4 -4 1 M23 30.3 q2 2.4 4 1"
                fill="none"
                stroke="#2a1e1a"
                strokeWidth="1.3"
                strokeLinecap="round"
            />
        </svg>
    );
}
