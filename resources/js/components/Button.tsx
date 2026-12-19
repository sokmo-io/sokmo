import { Link } from '@inertiajs/react';
import { useState, type ButtonHTMLAttributes, type ReactNode, type Ref } from 'react';

import { cn } from '@/lib/cn';

import { Icon, type IconSource } from './Icon';
import { Spinner } from './Spinner';

export type ButtonVariant = 'primary' | 'default' | 'danger' | 'invisible';
export type ButtonSize = 'sm' | 'md' | 'lg';

const variants: Record<ButtonVariant, string> = {
    primary:
        'border-black/10 bg-accent text-fg-on-emphasis shadow-xs hover:bg-accent-hover dark:border-white/10 [&_svg]:text-fg-on-emphasis',
    default: 'border-line bg-control text-fg shadow-xs hover:bg-control-hover [&_svg]:text-fg-muted',
    danger: 'border-line bg-control text-danger-fg shadow-xs hover:border-danger-emphasis hover:bg-danger-emphasis hover:text-fg-on-emphasis hover:[&_svg]:text-fg-on-emphasis',
    invisible: 'border-transparent bg-transparent text-fg hover:bg-hover [&_svg]:text-fg-muted',
};

// Primer's control heights: 28, 32 and 40 px. Phones get at least 40 px to hit.
const sizes: Record<ButtonSize, string> = {
    sm: 'h-7 gap-1.5 px-2.5 text-[13px] pointer-coarse:h-9',
    md: 'h-8 gap-2 px-3 text-sm pointer-coarse:h-10',
    lg: 'h-10 gap-2 px-4 text-sm',
};

interface CommonProps {
    variant?: ButtonVariant;
    size?: ButtonSize;
    icon?: IconSource;
    children: ReactNode;
    className?: string;
    /** Shows a paw spinner, marks the button busy and blocks double submits. */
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
        'inline-flex shrink-0 items-center justify-center rounded-md border font-medium leading-none whitespace-nowrap select-none transition-colors duration-100',
        // A busy button keeps its colour (it is working, not unavailable); a disabled one fades.
        busy ? 'cursor-progress' : 'disabled:cursor-not-allowed disabled:opacity-50 disabled:shadow-none',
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
