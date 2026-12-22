import { memo } from 'react';

import { tokensFor } from './logTokens';

const Line = memo(function Line({ text }: { text: string }) {
    return tokensFor(text).map((token, index) =>
        token.tone ? (
            <span key={index} className={token.tone}>
                {token.text}
            </span>
        ) : (
            token.text
        ),
    );
});

/** What a command printed, with the colours of the deploy log. Goes in a `<pre>`. */
export function OutputText({ text }: { text: string }) {
    return text
        .replace(/\s+$/, '')
        .split('\n')
        .map((line, index) => [index > 0 && '\n', <Line key={index} text={line} />]);
}
