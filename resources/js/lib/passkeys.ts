import { useEffect, useState } from 'react';

export function usePasskeySupport() {
    const [supported, setSupported] = useState(false);
    useEffect(() => {
        setSupported(
            typeof PublicKeyCredential !== 'undefined' &&
                typeof navigator.credentials?.create === 'function' &&
                typeof navigator.credentials?.get === 'function',
        );
    }, []);
    return supported;
}

function decode(value: string) {
    return Uint8Array.from(atob(value.replace(/-/g, '+').replace(/_/g, '/')), (char) => char.charCodeAt(0));
}

function encode(value: ArrayBuffer) {
    return btoa(Array.from(new Uint8Array(value), (byte) => String.fromCharCode(byte)).join(''))
        .replace(/\+/g, '-')
        .replace(/\//g, '_')
        .replace(/=+$/, '');
}

function descriptor(key: PublicKeyCredentialDescriptorJSON): PublicKeyCredentialDescriptor {
    return { ...key, type: 'public-key', id: decode(key.id), transports: key.transports as AuthenticatorTransport[] };
}

function creation(options: PublicKeyCredentialCreationOptionsJSON): PublicKeyCredentialCreationOptions {
    if (PublicKeyCredential.parseCreationOptionsFromJSON)
        return PublicKeyCredential.parseCreationOptionsFromJSON(options);
    return {
        ...options,
        challenge: decode(options.challenge),
        user: { ...options.user, id: decode(options.user.id) },
        excludeCredentials: options.excludeCredentials?.map(descriptor),
    } as PublicKeyCredentialCreationOptions;
}

function request(options: PublicKeyCredentialRequestOptionsJSON): PublicKeyCredentialRequestOptions {
    if (PublicKeyCredential.parseRequestOptionsFromJSON)
        return PublicKeyCredential.parseRequestOptionsFromJSON(options);
    return {
        ...options,
        challenge: decode(options.challenge),
        allowCredentials: options.allowCredentials?.map(descriptor),
    } as PublicKeyCredentialRequestOptions;
}

function serialize(credential: Credential | null) {
    if (!(credential instanceof PublicKeyCredential)) throw new Error('No passkey was selected.');
    if (credential.toJSON) return JSON.stringify(credential.toJSON());
    const response = credential.response as AuthenticatorAttestationResponse | AuthenticatorAssertionResponse;
    return JSON.stringify({
        id: credential.id,
        rawId: encode(credential.rawId),
        type: credential.type,
        clientExtensionResults: credential.getClientExtensionResults(),
        response: {
            clientDataJSON: encode(response.clientDataJSON),
            ...('attestationObject' in response
                ? { attestationObject: encode(response.attestationObject), transports: response.getTransports?.() }
                : {
                      authenticatorData: encode(response.authenticatorData),
                      signature: encode(response.signature),
                      userHandle: response.userHandle && encode(response.userHandle),
                  }),
        },
    });
}

async function options<T>(url: string, signal: AbortSignal, secondFactor = false): Promise<T> {
    const token = document.cookie.split('; ').find((cookie) => cookie.startsWith('XSRF-TOKEN='));
    const result = await fetch(url, {
        method: 'POST',
        signal,
        headers: {
            Accept: 'application/json',
            'Content-Type': 'application/json',
            'X-XSRF-TOKEN': decodeURIComponent(token?.slice('XSRF-TOKEN='.length) ?? ''),
        },
        body: JSON.stringify({ second_factor: secondFactor }),
    });
    if (result.status === 429) throw new Error('Too many attempts. Please try again later.');
    if (!result.ok || result.redirected)
        throw new Error('Couldn’t start verification. Refresh the page and try again.');
    return (await result.json()).publicKey;
}

export async function addPasskey(signal: AbortSignal) {
    const json = await options<PublicKeyCredentialCreationOptionsJSON>('/settings/security/passkeys/options', signal);
    return serialize(await navigator.credentials.create({ publicKey: creation(json), signal }));
}

export async function getPasskey(signal: AbortSignal, mode: 'login' | 'conditional' | 'second') {
    const json = await options<PublicKeyCredentialRequestOptionsJSON>(
        '/login/passkey/options',
        signal,
        mode === 'second',
    );
    return serialize(
        await navigator.credentials.get({
            publicKey: request(json),
            mediation: mode === 'conditional' ? 'conditional' : 'optional',
            signal,
        }),
    );
}

export function passkeyError(error: unknown) {
    if (error instanceof DOMException && error.name === 'InvalidStateError')
        return 'That passkey is already registered.';
    if (error instanceof DOMException && error.name === 'NotAllowedError')
        return 'Passkey request cancelled or timed out.';
    return error instanceof Error && error.name === 'Error'
        ? error.message
        : 'Couldn’t use that passkey. Please try again.';
}
