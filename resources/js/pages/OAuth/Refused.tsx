import { ActionBar } from '@/components/ActionBar';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';

interface Props {
    client_name: string;
    redirect_host: string;
    /** The address of the app, with the reason in it. */
    back: string;
}

/** An app asked for something Sokmo does not do. The person decides whether to go back to it. */
export default function Refused({ client_name, redirect_host, back }: Props) {
    return (
        <AuthFrame features={false}>
            <div className="flex flex-col gap-5">
                <header className="flex flex-col gap-2">
                    <div className="text-xs font-medium text-fg-muted">Unverified app</div>
                    <h1 className="text-[22px] font-semibold leading-tight tracking-tight wrap-anywhere">
                        <bdi>{client_name}</bdi> could not connect
                    </h1>
                    <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">
                        It asked in a way Sokmo does not support. Nothing was allowed.
                    </p>
                </header>
                <div className="rounded-md border border-line bg-sunken px-3 py-2.5 text-[13px] text-fg-2">
                    The app is at <bdi className="font-mono wrap-anywhere text-fg">{redirect_host}</bdi>
                    <p className="mt-1 text-xs text-fg-muted">Only go back if you just came from there.</p>
                </div>
                <ActionBar>
                    <Button href={back} external variant="default">
                        Back to the app
                    </Button>
                    <Button href="/agents">Open AI clients</Button>
                </ActionBar>
            </div>
        </AuthFrame>
    );
}
