import { Link } from '@inertiajs/react';
import { useEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode, type Ref } from 'react';

import { cn } from '@/lib/cn';

import { Icon, type IconSource } from './Icon';
import { Spinner } from './Spinner';

export type ButtonVariant = 'primary' | 'default' | 'danger' | 'destructive' | 'invisible';
export type ButtonSize = 'sm' | 'md' | 'lg';

// The primary button is the brand green with white on it (5.4:1 dark, 5.8:1 light).
const variants: Record<ButtonVariant, string> = {
    primary:
        'border-transparent bg-accent text-fg-on-accent shadow-[inset_0_1px_0_rgb(255_255_255/0.12)] hover:bg-accent-hover active:bg-accent-active [&_svg]:text-fg-on-accent',
    default:
        'border-line-strong/70 bg-subtle text-fg hover:border-line-strong hover:bg-raised [&_svg]:text-fg-2 light:bg-panel light:hover:bg-subtle',
    destructive: 'border-transparent bg-destructive text-white hover:bg-destructive-hover [&_svg]:text-white',
    danger: 'border-danger-line bg-transparent text-danger-fg hover:bg-danger-muted [&_svg]:text-danger-fg',
    invisible: 'border-transparent bg-transparent text-fg-2 hover:bg-hover hover:text-fg [&_svg]:text-current',
};

/* Buttons say what they do in words, with a small line icon in front (direction E). */
function shownIcon(icon: IconSource | undefined): IconSource | undefined {
    return icon;
}

// Control heights: 26, 32 and 40 px. Mobile controls have a 44px minimum in app.css, except
// buttons: they stay 32 or 36px to the eye and keep a 44px touch area (see app.css).
const sizes: Record<ButtonSize, string> = {
    sm: 'tap-compact h-[26px] gap-1.5 px-2.5 text-[12px] pointer-coarse:h-8',
    md: 'h-8 gap-[7px] px-3 text-[12.5px] pointer-coarse:h-9',
    lg: 'h-10 gap-2 px-4 text-[13px]',
};

interface CommonProps {
    variant?: ButtonVariant;
    size?: ButtonSize;
    icon?: IconSource;
    children: ReactNode;
    className?: string;
    /** Marks the button busy and blocks double submits; a spinner shows if it takes more than a moment. */
    loading?: boolean;
    /**
     * The label while loading, e.g. "Deploying…". Both labels share one grid
     * cell, so the button keeps its width when the label changes.
     */
    loadingText?: ReactNode;
}

interface LinkButtonProps extends CommonProps {
    href: string;
    /** A non-GET method renders a real <button> that Inertia submits. */
    method?: 'get' | 'post' | 'delete';
    preserveScroll?: boolean;
    disabled?: boolean;
    /**
     * A full-page link to another site (GitHub), not an Inertia visit.
     * `newTab` opens it in a new tab and says so to screen readers.
     */
    external?: boolean;
    newTab?: boolean;
}

interface NativeButtonProps
    extends CommonProps, Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'children' | 'className'> {
    href?: undefined;
    ref?: Ref<HTMLButtonElement>;
}

export type ButtonProps = LinkButtonProps | NativeButtonProps;

function classesFor(variant: ButtonVariant, size: ButtonSize, icon: boolean, extra?: string, busy = false): string {
    return cn(
        // ui-press: shrinks to 97% while held (160 ms ease-out); colours change on plain ease.
        'ui-press inline-flex shrink-0 items-center justify-center rounded-md border font-medium leading-none tracking-[-0.005em] whitespace-nowrap select-none',
        // A busy button keeps its colour (it is working, not unavailable); a disabled one fades.
        busy ? 'cursor-progress' : 'disabled:cursor-not-allowed disabled:opacity-45',
        variants[variant],
        sizes[size],
        icon && (size === 'sm' ? 'pl-2' : 'pl-2.5'),
        extra,
    );
}

/** A Primer-style button. Give it `href` to make it an Inertia link. */
export function Button(props: ButtonProps) {
    return props.href !== undefined ? <LinkButton {...props} /> : <NativeButton {...props} />;
}

/** Whether to show the work: only after 100 ms, so quick work does not flicker, and then for at least 500 ms. */
function useShownBusy(loading: boolean): boolean {
    const [shown, setShown] = useState(loading);
    const since = useRef(0);
    useEffect(() => {
        since.current = Date.now();
    }, [shown]);
    useEffect(() => {
        if (loading === shown) return;
        const wait = loading ? 100 : Math.max(0, since.current + 500 - Date.now());
        const timer = window.setTimeout(() => setShown(loading), wait);
        return () => window.clearTimeout(timer);
    }, [loading, shown]);
    return shown;
}

interface ContentProps {
    icon?: IconSource;
    size: ButtonSize;
    /** The width is the same either way. */
    loading: boolean;
    loadingText?: ReactNode;
    children: ReactNode;
}

function Content({ icon, size, loading, loadingText, children }: ContentProps) {
    // 16 px in a button; the small 26 px button keeps 14 px.
    const iconSize = size === 'sm' ? 14 : 16;
    return (
        <>
            {icon && (loading ? <Spinner size={iconSize} /> : <Icon name={icon} size={iconSize} />)}
            {loadingText === undefined ? (
                loading && !icon ? (
                    <span className="relative">
                        <span className="opacity-0">{children}</span>
                        <span className="absolute inset-0 grid place-items-center">
                            <Spinner size={iconSize} />
                        </span>
                    </span>
                ) : (
                    <span className="trim-text">{children}</span>
                )
            ) : (
                <span className="grid items-center">
                    <span className={cn('trim-text [grid-area:1/1]', loading && 'invisible')}>{children}</span>
                    <span
                        aria-hidden={!loading}
                        className={cn(
                            'inline-flex items-center justify-center gap-1.5 [grid-area:1/1]',
                            !loading && 'invisible',
                        )}
                    >
                        {!icon && <Spinner size={iconSize} />}
                        <span className="trim-text">{loadingText}</span>
                    </span>
                </span>
            )}
        </>
    );
}

function LinkButton({
    href,
    method = 'get',
    preserveScroll,
    disabled,
    variant = 'primary',
    size = 'md',
    icon,
    children,
    className,
    loading = false,
    loadingText,
    external = false,
    newTab = false,
}: LinkButtonProps) {
    icon = shownIcon(icon);
    const [pending, setPending] = useState(false);
    const working = loading || pending;
    const shown = useShownBusy(working);
    const busy = working || shown;
    const posts = method !== 'get';

    if (external) {
        return (
            <a
                href={href}
                target={newTab ? '_blank' : undefined}
                rel={newTab ? 'noopener noreferrer' : undefined}
                className={classesFor(variant, size, Boolean(icon), className)}
            >
                <Content icon={icon} size={size} loading={false}>
                    {children}
                    {newTab && <span className="sr-only"> (opens in a new tab)</span>}
                </Content>
            </a>
        );
    }

    return (
        <Link
            href={href}
            method={method}
            as={posts ? 'button' : 'a'}
            preserveScroll={preserveScroll}
            disabled={disabled}
            aria-disabled={(posts && busy) || undefined}
            aria-busy={busy || undefined}
            onClick={posts && busy ? (event) => event.preventDefault() : undefined}
            onStart={posts ? () => setPending(true) : undefined}
            onFinish={posts ? () => setPending(false) : undefined}
            className={classesFor(variant, size, Boolean(icon), className, busy)}
        >
            <Content icon={icon} size={size} loading={shown} loadingText={loadingText}>
                {children}
            </Content>
        </Link>
    );
}

function NativeButton({
    variant = 'primary',
    size = 'md',
    icon,
    children,
    className,
    loading = false,
    loadingText,
    type = 'button',
    disabled,
    onClick,
    ...rest
}: NativeButtonProps) {
    icon = shownIcon(icon);
    // A busy button stays focusable (aria-disabled, not disabled): a disabled one
    // drops focus to <body>, and the next Tab lands on "Skip to content".
    const shown = useShownBusy(loading);
    const working = loading || shown;
    const busy = working && !disabled;
    return (
        <button
            type={type}
            disabled={disabled}
            aria-disabled={busy || undefined}
            aria-busy={working || undefined}
            onClick={(event) => {
                if (busy) {
                    event.preventDefault();
                    return;
                }
                onClick?.(event);
            }}
            className={classesFor(variant, size, Boolean(icon), className, working)}
            {...rest}
        >
            <Content icon={icon} size={size} loading={shown} loadingText={loadingText}>
                {children}
            </Content>
        </button>
    );
}
