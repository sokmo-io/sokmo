import { usePage } from '@inertiajs/react';
import { useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { Choice, Field, TextInput } from '@/components/Field';
import { Icon, type IconSource } from '@/components/Icon';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { accountName, accountProblem, registerAddress } from '@/lib/githubAccount';
import { notify } from '@/lib/toasts';
import type { SharedProps } from '@/types/shared';

type Owner = 'organization' | 'own';

const named = (icon: IconSource, text: string) => (
    <span className="flex items-center gap-1.5">
        <Icon name={icon} size={16} className="shrink-0 text-fg-2" />
        {text}
    </span>
);

/**
 * Asks whose repositories they are, and sends the manifest of the app to that account on GitHub. A plain form post
 * and not an Inertia one, because GitHub answers with a page of its own.
 */
export function Registration({
    registerUrl,
    manifest,
    organization,
    ask,
    children,
}: {
    registerUrl: string;
    manifest: string;
    organization?: string | null;
    /** Asks the person first. The form goes to GitHub only after `register`. */
    ask?: () => void;
    /** What stands below the choice, with a submit button. */
    children: (leaving: boolean, register: () => void) => ReactNode;
}) {
    const { demo } = usePage<Pick<SharedProps, 'demo'>>().props;
    const form = useRef<HTMLFormElement>(null);
    const agreed = useRef(false);
    const [owner, setOwner] = useState<Owner>('organization');
    const [typed, setTyped] = useState(organization ?? '');
    const [error, setError] = useState<string>();
    const [leaving, setLeaving] = useState(false);
    const errors = useMemo(() => (error ? { error } : {}), [error]);
    const focusError = useFocusFirstError(form, errors);
    const name = accountName(typed);
    const wanted = owner === 'organization' && accountProblem(name) === null ? name : null;

    // Coming back with the browser's back button restores this page from the cache, mid-"leaving".
    useEffect(() => {
        const reset = (event: PageTransitionEvent) => event.persisted && setLeaving(false);
        window.addEventListener('pageshow', reset);
        return () => window.removeEventListener('pageshow', reset);
    }, []);

    function send(event: FormEvent<HTMLFormElement>) {
        const problem = owner === 'organization' ? accountProblem(name) : null;
        if (demo) {
            // This form goes to GitHub and not to the panel, which refuses everything else in a demo.
            event.preventDefault();
            notify('info', 'This is off in the demo. On your own Sokmo it works.');
        } else if (problem) {
            event.preventDefault();
            setError(problem);
            focusError();
        } else if (ask && !agreed.current) {
            event.preventDefault();
            ask();
        } else {
            setLeaving(true);
        }
        agreed.current = false;
    }

    return (
        <form
            ref={form}
            method="post"
            action={registerAddress(registerUrl, wanted)}
            onSubmit={send}
            aria-label="Register the GitHub App"
            className="flex flex-col gap-4"
            noValidate
        >
            <input type="hidden" name="manifest" value={manifest} />
            <Choice
                legend="Whose repositories are they?"
                name="owner"
                value={owner}
                onChange={(value: Owner) => {
                    setOwner(value);
                    setError(undefined);
                }}
                options={[
                    {
                        value: 'organization',
                        label: named('team', 'An organization'),
                        description: 'You need to be an owner of it.',
                    },
                    {
                        value: 'own',
                        label: named('user', 'My own account'),
                        description: 'Repositories under your name.',
                    },
                ]}
            />
            {owner === 'organization' && (
                <Field
                    label="Name of the organization"
                    hint={
                        <>
                            As in github.com/<span className="font-medium text-fg">{wanted ?? 'acme-labs'}</span>
                        </>
                    }
                    error={error}
                    className="max-w-md"
                >
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            mono
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={typed}
                            onChange={(event) => {
                                setTyped(event.target.value);
                                setError(undefined);
                            }}
                            placeholder="acme-labs"
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            maxLength={200}
                        />
                    )}
                </Field>
            )}
            {children(leaving, () => {
                agreed.current = true;
                form.current?.requestSubmit();
            })}
        </form>
    );
}
