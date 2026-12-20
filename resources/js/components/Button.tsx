import { Link } from '@inertiajs/react';
import { useState, type ButtonHTMLAttributes, type ReactNode, type Ref } from 'react';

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
// small buttons: they stay 32px to the eye and keep a 44px touch area (tap-compact).
const sizes: Record<ButtonSize, string> = {
    sm: 'tap-compact h-[26px] gap-1.5 px-2.5 text-[12px] pointer-coarse:h-8',
    md: 'h-8 gap-[7px] px-3 text-[12.5px] pointer-coarse:h-10',
    lg: 'h-10 gap-2 px-4 text-[13px]',
};

interface CommonProps {
    variant?: ButtonVariant;
    size?: ButtonSize;
    icon?: IconSource;
    children: ReactNode;
    className?: string;
    /** Shows a spinner, marks the button busy and blocks double submits. */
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

interface ContentProps {
    icon?: IconSource;
    size: ButtonSize;
    loading: boolean;
    loadingText?: ReactNode;
    children: ReactNode;
}

function Content({ icon, size, loading, loadingText, children }: ContentProps) {
    // 16 px in a button; the small 26 px button keeps 14 px.
    const iconSize = size === 'sm' ? 14 : 16;
    return (
        <>
            {loading ? <Spinner size={iconSize} /> : icon && <Icon name={icon} size={iconSize} />}
            {loadingText === undefined ? (
                <span>{children}</span>
            ) : (
                <span className="grid">
                    <span className={cn('[grid-area:1/1]', loading && 'invisible')}>{children}</span>
                    <span aria-hidden={!loading} className={cn('[grid-area:1/1]', !loading && 'invisible')}>
                        {loadingText}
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
    const busy = loading || pending;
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
            disabled={disabled || (posts && busy)}
            aria-busy={busy || undefined}
            onStart={posts ? () => setPending(true) : undefined}
            onFinish={posts ? () => setPending(false) : undefined}
            className={classesFor(variant, size, Boolean(icon) || busy, className, busy)}
        >
            <Content icon={icon} size={size} loading={busy} loadingText={loadingText}>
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
    const busy = loading && !disabled;
    return (
        <button
            type={type}
            disabled={disabled}
            aria-disabled={busy || undefined}
            aria-busy={loading || undefined}
            onClick={(event) => {
                if (busy) {
                    event.preventDefault();
                    return;
                }
                onClick?.(event);
            }}
            className={classesFor(variant, size, Boolean(icon) || loading, className, loading)}
            {...rest}
        >
            <Content icon={icon} size={size} loading={loading} loadingText={loadingText}>
                {children}
            </Content>
        </button>
    );
}
