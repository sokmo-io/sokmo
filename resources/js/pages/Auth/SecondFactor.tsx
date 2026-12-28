import { HttpCancelledError } from '@inertiajs/core';
import { router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, type ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { quietLink } from '@/components/CantSignIn';
import { CodeInput, EMPTY_CODE } from '@/components/CodeInput';
import { ConfirmIdentity } from '@/components/ConfirmIdentity';
import { FormAlert } from '@/components/FormAlert';
import { GuideLink } from '@/components/GuideLink';
import { EmptyArt } from '@/components/illustrations';
import { ToastViewport } from '@/components/Toast';
import { useFlash } from '@/hooks/useFlash';
import { useNow } from '@/hooks/useNow';
import { useStartSetup } from '@/hooks/useStartSetup';
import { addPasskey, passkeyError, usePasskeySupport } from '@/lib/passkeys';
import { downloadCodes, groupSecret, qrSource, REMOVED, setupEnd } from '@/lib/twoFactor';
import type { SettingsSecurityPageProps, TwoFactorState } from '@/types/pages';

const PAGES: Record<string, string> = {
    '/': 'Overview',
    '/agents': 'AI clients',
    '/backups': 'Backups',
    '/connections': 'Connections',
    '/github': 'GitHub',
    '/servers': 'Servers',
    '/sites': 'Sites',
};

/** An owner or admin has no second factor yet. One thing to do, without a menu that leads nowhere. */
export default function SecondFactor({ two_factor: state, this_device: device }: SettingsSecurityPageProps) {
    const codes = useFlash().recovery_codes?.join('\n') ?? null;
    const now = useNow(1000, state.pending);
    const ended = state.pending && now >= setupEnd(state);
    const [choosing, setChoosing] = useState(false);
    // What this tab said it opens. Another tab can ask for another page meanwhile.
    const [next] = useState(state.next ?? '/');

    return (
        <AuthFrame features={false}>
            {codes ? (
                <Codes text={codes} next={next} />
            ) : state.enabled ? (
                <CodesMissing next={next} />
            ) : state.pending && !ended && !choosing ? (
                <Authenticator key={state.secret} state={state} onBack={() => setChoosing(true)} />
            ) : (
                <Choice
                    state={state}
                    ended={ended}
                    device={device}
                    next={next}
                    onStart={() => setChoosing(false)}
                    waits={state.pending && !ended}
                />
            )}
            <ToastViewport />
            <ConfirmIdentity />
        </AuthFrame>
    );
}

function Head({
    art,
    title,
    focus = false,
    children,
}: {
    art?: 'passkey' | 'verify' | 'recovery';
    title: string;
    focus?: boolean;
    children: ReactNode;
}) {
    const heading = useRef<HTMLHeadingElement>(null);
    // The button that was pressed is gone.
    useEffect(() => {
        if (focus) heading.current?.focus();
    }, [focus]);

    return (
        <div className="flex flex-col items-center gap-2 text-center">
            {art && (
                <div className="mb-2">
                    <EmptyArt name={art} />
                </div>
            )}
            <h1 ref={heading} tabIndex={-1} className="text-display outline-offset-4">
                {title}
            </h1>
            <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">{children}</p>
        </div>
    );
}

function Choice({
    state,
    ended,
    device,
    next,
    onStart,
    waits,
}: {
    state: TwoFactorState;
    ended: boolean;
    device?: string;
    next: string;
    /** The way with the app was chosen. */
    onStart: () => void;
    /** Its setup is on this page already. */
    waits: boolean;
}) {
    const supported = usePasskeySupport();
    const errors = (usePage().props.errors ?? {}) as Record<string, string | undefined>;
    const setup = useStartSetup(Boolean(state.paused), onStart);
    const passkey = useForm({ name: '', credential: '' });
    const [waiting, setWaiting] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const pending = useRef<AbortController | null>(null);
    useEffect(() => () => pending.current?.abort(), []);
    const busy = waiting || passkey.processing;
    const page = PAGES[next.split('?')[0]];

    function useApp() {
        // The browser may still wait for the passkey, or the panel for its answer.
        pending.current?.abort();
        if (waits) onStart();
        else setup.start();
    }

    async function add() {
        setError(null);
        setWaiting(true);
        const controller = new AbortController();
        pending.current = controller;
        try {
            const credential = await addPasskey(controller.signal);
            if (controller.signal.aborted) return;
            passkey.transform(() => ({ name: device || 'Passkey', credential }));
            passkey.post('/settings/security/passkeys', {
                onError: (failed) => setError(Object.values(failed)[0] ?? 'Couldn’t save the passkey. Try again.'),
            });
        } catch (failed) {
            if (!controller.signal.aborted && !(failed instanceof HttpCancelledError)) setError(passkeyError(failed));
        } finally {
            setWaiting(false);
        }
    }

    return (
        <div className="flex flex-col gap-5">
            <Head art="passkey" title="One more step">
                {state.removed
                    ? REMOVED
                    : 'You can change servers, so a password alone is not enough. Add a second way to prove it is you.'}
            </Head>
            {ended && (
                <p role="status" className="text-center text-[12.5px] text-pretty text-attention-fg">
                    The setup of your app ended after 15 minutes. Start again, and delete the old Sokmo entry in the
                    app.
                </p>
            )}
            <FormAlert messages={[error, setup.error, errors.code]} />
            {supported ? (
                <>
                    <div className="flex flex-col gap-2">
                        <Button icon="token" loading={busy} loadingText="Waiting for your passkey" onClick={add}>
                            Use Touch ID or a passkey
                        </Button>
                        <p className="text-center text-[12.5px] text-fg-muted">The quickest. No phone needed.</p>
                    </div>
                    <div className="flex items-center gap-3 text-xs text-fg-subtle before:h-px before:flex-1 before:bg-line after:h-px after:flex-1 after:bg-line">
                        or
                    </div>
                </>
            ) : null}
            <Button
                variant={supported ? 'default' : 'primary'}
                disabled={passkey.processing}
                loading={setup.busy}
                loadingText="Starting"
                onClick={useApp}
            >
                {waits || state.paused ? 'Go on with the app on your phone' : 'Use an app on your phone'}
            </Button>
            <div className="flex flex-col gap-3">
                <p className="border-t border-line pt-4 text-center text-[12.5px] text-fg-muted">
                    Then Sokmo opens{' '}
                    {page ? <span className="font-medium text-fg">{page}</span> : 'the page you asked for'}.
                </p>
                <div className="flex flex-wrap items-center justify-center gap-x-3">
                    <GuideLink to="two-factor" />
                    <button type="button" className={quietLink} onClick={() => router.post('/logout')}>
                        Sign out
                    </button>
                </div>
            </div>
        </div>
    );
}

function Authenticator({ state, onBack }: { state: TwoFactorState; onBack: () => void }) {
    const [digits, setDigits] = useState(EMPTY_CODE);
    const [error, setError] = useState<string>();
    const inputs = useRef<Array<HTMLInputElement | null>>([]);
    const form = useForm({ code: '' });
    const qr = qrSource(state.qr_svg);

    function confirm(code: string) {
        if (form.processing) return;
        if (code.length !== 6) {
            setError('Enter all six digits.');
            inputs.current[digits.indexOf('')]?.focus();
            return;
        }
        form.transform(() => ({ code }));
        form.post('/settings/two-factor/confirm', {
            onError: (failed) => {
                setError(failed.code ?? Object.values(failed)[0]);
                setDigits(EMPTY_CODE);
                inputs.current[0]?.focus();
            },
        });
    }

    return (
        <div className="flex flex-col gap-5">
            <Head title="Scan this with your app" focus>
                Use Google Authenticator, 1Password or any app that makes six-digit codes.
            </Head>
            <div className="flex flex-col items-center gap-3">
                {qr ? (
                    <img
                        src={qr}
                        width={184}
                        height={184}
                        alt="QR code to add Sokmo to your authenticator app"
                        className="size-[184px] rounded-md border border-line bg-white p-2 [image-rendering:pixelated]"
                    />
                ) : (
                    <p className="text-center text-[12.5px] text-fg-muted">
                        The QR code couldn’t be drawn. Type the key instead.
                    </p>
                )}
                {state.otpauth_url && (
                    <a
                        href={state.otpauth_url}
                        className="min-h-10 content-center text-[12.5px] font-medium text-accent-fg hover:underline sm:hidden"
                    >
                        On this phone? Open it in your app
                    </a>
                )}
                {state.secret && (
                    <details className="w-full text-center text-[12.5px] text-fg-muted" open={!qr}>
                        <summary className="min-h-6 cursor-pointer content-center hover:text-fg pointer-coarse:min-h-11">
                            Can’t scan it? Type the key
                        </summary>
                        <div className="mt-2 flex flex-col items-center gap-2">
                            <code className="w-full rounded-md border border-line bg-sunken px-3 py-[7px] font-mono text-[12.5px] leading-[18px] tracking-wider break-all text-fg">
                                {groupSecret(state.secret)}
                            </code>
                            <CopyButton value={state.secret.replace(/\s+/g, '')} label="Copy key" />
                        </div>
                    </details>
                )}
            </div>
            <form
                noValidate
                className="flex flex-col gap-3"
                onSubmit={(event) => {
                    event.preventDefault();
                    confirm(digits.join(''));
                }}
            >
                <p className="text-center text-[12.5px] text-fg-muted">Then type the code that the app shows.</p>
                <CodeInput
                    digits={digits}
                    inputs={inputs}
                    takesFocus={false}
                    invalid={Boolean(error)}
                    describedBy={error ? 'step-code-error' : undefined}
                    readOnly={form.processing}
                    onDigits={(next) => {
                        setError(undefined);
                        setDigits(next);
                    }}
                    onComplete={confirm}
                />
                {error && (
                    <p id="step-code-error" role="alert" className="text-xs text-danger-fg">
                        {error}
                    </p>
                )}
                <Button type="submit" loading={form.processing} loadingText="Checking">
                    Confirm
                </Button>
                <Button variant="invisible" disabled={form.processing} onClick={onBack}>
                    Back
                </Button>
            </form>
        </div>
    );
}

/** The connection broke after the factor was on, or another tab had the codes. */
function CodesMissing({ next }: { next: string }) {
    return (
        <div className="flex flex-col gap-5">
            <Head art="recovery" title="Your second step is on" focus>
                The recovery codes were shown once, and not on this page. If you did not save them, add a passkey as a
                spare under Security, so that a lost phone does not lock you out.
            </Head>
            <div className="flex flex-col gap-2">
                <Button onClick={() => window.location.assign('/settings/security')}>Open Security</Button>
                <Button variant="invisible" onClick={() => window.location.assign(next)}>
                    I have the codes, go on
                </Button>
            </div>
        </div>
    );
}

function Codes({ text, next }: { text: string; next: string }) {
    return (
        <div className="flex flex-col gap-5">
            <Head art="recovery" title="Save these codes" focus>
                They are your way in when the passkey or the phone is lost. Each one works once, and they are shown only
                now.
            </Head>
            <ul
                aria-label="Recovery codes"
                className="grid grid-cols-2 gap-x-4 gap-y-1 rounded-md border border-line bg-sunken p-3 text-center font-mono text-[12.5px] text-fg max-[340px]:grid-cols-1"
            >
                {text.split('\n').map((code) => (
                    <li key={code} className="py-0.5 select-all">
                        {code}
                    </li>
                ))}
            </ul>
            <div className="flex flex-wrap justify-center gap-2">
                <CopyButton value={text} label="Copy all codes" />
                <Button variant="default" icon="backup" onClick={() => downloadCodes(text)}>
                    Download .txt
                </Button>
            </div>
            {/* A whole page load: the codes do not stay behind in this tab, and the page can be a download. */}
            <Button onClick={() => window.location.assign(next)}>I saved them, go on</Button>
        </div>
    );
}
