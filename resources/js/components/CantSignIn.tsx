import { useEffect, useRef, useState } from 'react';

import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { CommandBox } from '@/components/CommandBox';

/** An address that stays one word in a shell, whatever was typed. */
const plainEmail = /^[a-z0-9][a-z0-9._+-]*@[a-z0-9][a-z0-9.-]*$/i;

export const quietLink =
    'inline-flex min-h-8 cursor-pointer items-center rounded-sm px-2 text-xs text-fg-muted hover:text-fg hover:underline pointer-coarse:min-h-11';

/** The way back in after a lost password or second factor. It stands on the card in place of the sign-in. */
export function CantSignIn({
    email = '',
    lostSecondFactor = false,
    onBack,
}: {
    email?: string;
    lostSecondFactor?: boolean;
    onBack: () => void;
}) {
    const [both, setBoth] = useState(lostSecondFactor);
    const title = useRef<HTMLHeadingElement>(null);
    useEffect(() => title.current?.focus(), []);

    const typed = email.trim();
    const known = plainEmail.test(typed);
    const command = `sudo sokmo-rescue ${known ? typed : 'you@example.com'}${both ? ' --second-factor' : ''}`;
    return (
        <div className="flex flex-col gap-5">
            <div className="flex flex-col gap-1.5 text-center">
                <h1 ref={title} tabIndex={-1} className="text-display outline-none">
                    Can’t sign in?
                </h1>
                <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                    Anyone with root on the panel’s server can make a link that opens your account again.
                </p>
            </div>
            <ol className="flex flex-col gap-5 text-[12.5px] leading-relaxed">
                <li className="flex flex-col gap-2.5">
                    <p>
                        <span className="font-medium">1. Run this on the panel’s server</span>
                        {!known && <span className="text-fg-muted">, with the email of your account</span>}
                    </p>
                    <CommandBox value={command} label="Copy the command" />
                    <label className="-my-1 flex min-h-8 cursor-pointer items-center gap-2.5 self-start pointer-coarse:min-h-11">
                        <Checkbox checked={both} onCheckedChange={setBoth} />
                        My passkey or authenticator app is lost too
                    </label>
                </li>
                <li>
                    <p className="font-medium">2. Open the link it prints and choose a new password</p>
                    <p className="text-fg-muted">The link works once, for 15 minutes.</p>
                </li>
            </ol>
            <p className="text-[12.5px] leading-relaxed text-fg-muted">
                Not your server? Ask an owner of your team to do this for you.
            </p>
            <Button variant="default" onClick={onBack}>
                Back to sign in
            </Button>
        </div>
    );
}
