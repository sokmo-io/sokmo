import { useForm } from '@inertiajs/react';
import { useRef, type FormEvent } from 'react';

import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { notAPassword } from '@/lib/notAPassword';

import { ActionBar } from './ActionBar';
import { Button } from './Button';
import { Field } from './Field';
import { PasswordInput } from './PasswordInput';

const TOKEN_HELP = 'https://docs.digitalocean.com/reference/api/create-personal-access-token/';

/** How to make the token, its scopes and the field to paste it in. */
export function DigitalOceanToken({
    scopes,
    label,
    cancel,
    onDone,
    onBusy,
}: {
    scopes: string[];
    label: string;
    cancel?: string | (() => void);
    onDone?: () => void;
    onBusy?: (busy: boolean) => void;
}) {
    const form = useForm({ api_token: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!form.data.api_token.trim()) {
            form.setError('api_token', 'Paste the token.');
            focusError();
            return;
        }
        form.put('/digitalocean', {
            preserveScroll: true,
            onStart: () => onBusy?.(true),
            onFinish: () => onBusy?.(false),
            onSuccess: () => {
                form.reset();
                onDone?.();
            },
            onError: focusError,
        });
    }

    return (
        <form ref={formRef} noValidate onSubmit={submit} className="@container grid min-w-0 grid-cols-1 gap-5">
            <ol className="grid min-w-0 list-decimal gap-3 pl-5 text-ui text-fg-2 marker:text-fg-muted">
                <li>
                    In DigitalOcean, open <strong className="font-medium text-fg">API</strong>, press{' '}
                    <strong className="font-medium text-fg">Generate New Token</strong> and choose{' '}
                    <strong className="font-medium text-fg">Custom Scopes</strong>.{' '}
                    <a
                        href={TOKEN_HELP}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="tap-compact text-accent-fg underline"
                    >
                        How to make a token<span className="sr-only"> (opens in a new tab)</span>
                    </a>
                </li>
                <li>
                    Pick these scopes and no others:
                    <ul
                        aria-label="Scopes"
                        className="mt-2 grid grid-cols-2 gap-x-4 gap-y-1 rounded-md border border-line bg-code px-3 py-2.5 font-mono text-[11.5px] text-code-fg @md:grid-cols-3 @xl:grid-cols-5"
                    >
                        {scopes.map((scope) => (
                            <li key={scope}>{scope}</li>
                        ))}
                    </ul>
                </li>
                <li>Copy the token. DigitalOcean shows it once.</li>
            </ol>
            <Field
                label="Personal access token"
                hint="Sokmo stores it encrypted and never shows it again."
                error={form.errors.api_token}
            >
                {({ id, describedBy, invalid }) => (
                    <PasswordInput
                        id={id}
                        what="token"
                        {...notAPassword}
                        data-autofocus
                        mono
                        name="api_token"
                        autoComplete="off"
                        maxLength={256}
                        required
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={form.data.api_token}
                        onChange={(event) => {
                            form.setData('api_token', event.target.value);
                            if (form.errors.api_token) form.clearErrors('api_token');
                        }}
                    />
                )}
            </Field>
            <ActionBar cancel={cancel} busy={form.processing}>
                <Button type="submit" loading={form.processing} loadingText="Checking">
                    {label}
                </Button>
            </ActionBar>
        </form>
    );
}
