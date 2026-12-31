import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { CommandBox } from '@/components/CommandBox';
import { ToastViewport } from '@/components/Toast';
import { INSTALL } from '@/lib/installer';

/** For every private link of the installer that does not work. It must not say why, nor whether there is an owner. */
export default function SetupLink({ docker }: { docker: boolean }) {
    return (
        <AuthFrame aside={false}>
            <div className="flex flex-col gap-6">
                <div className="flex flex-col gap-1.5 text-center">
                    <h1 className="text-display text-balance">This link no longer works</h1>
                    <p className="mx-auto max-w-[56ch] text-[13px] leading-relaxed text-pretty text-fg-muted">
                        The private link for the first account works once, for 24 hours, and{' '}
                        {docker ? 'the next start of the container' : 'a new run of the installer'} replaces it. Your
                        domain is right, because the panel answers here.
                    </p>
                </div>
                {docker ? <Container /> : <Installed />}
                <div className="flex flex-col items-center gap-3 border-t border-line pt-6 text-center">
                    <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                        With an account you need no link.
                    </p>
                    <Button href="/login">Sign in</Button>
                </div>
            </div>
            <ToastViewport />
        </AuthFrame>
    );
}

function Installed() {
    return (
        <>
            <section className="flex flex-col gap-2">
                <h2 className="text-[13px] font-medium text-fg">See the newest link</h2>
                <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                    Run this on the panel’s server, then open the link that it prints:
                </p>
                <CommandBox value="sudo cat /root/sokmo-setup-link" label="Copy command" />
            </section>
            <section className="flex flex-col gap-2">
                <h2 className="text-[13px] font-medium text-fg">Get a new link</h2>
                <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                    If that one does not work either, run the installer again. It keeps your settings and brings the
                    newest version. It prints a link only while there is no account yet. Otherwise, sign in.
                </p>
                <CommandBox value={INSTALL} label="Copy command" />
            </section>
        </>
    );
}

function Container() {
    return (
        <section className="flex flex-col gap-2">
            <h2 className="text-[13px] font-medium text-fg">Get a new link</h2>
            <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                Start the container again and open the last link that it prints. It prints one only while there is no
                account yet. Otherwise, sign in.
            </p>
            <CommandBox value="docker restart sokmo" label="Copy command" />
            <CommandBox value="docker logs -f --tail 5 sokmo" label="Copy command" />
        </section>
    );
}
