# When you cannot sign in

A lost password, passkey or authenticator app does not close the panel. Whoever has root on the panel's server can make a
link that opens one account again. No email is needed.

## Get new recovery codes

If you can still sign in, open **Settings → Security**. Under **Recovery codes**, choose **Get new codes**, then
**Replace codes**. Confirm it’s you if asked. The old codes stop working immediately. Your passkeys and authenticator
app keep working.

Choose **Copy all codes** or **Download .txt** and save the eight new codes somewhere safe. Sokmo shows them once.
Each code works once after your password. The page warns you when two or fewer remain. When none remain, only
the authenticator app or passkey that you set up completes the sign-in.

## Open an account again

1. Sign in to the panel's server with SSH and run this with the email of the account:

   ```bash
   sudo sokmo-rescue alex@example.com
   ```

   When the passkey or the authenticator app is lost too, add `--second-factor`:

   ```bash
   sudo sokmo-rescue alex@example.com --second-factor
   ```

   Without an email, the command lists the owners of the panel.

2. Open the link that it prints, choose a new password and save it. Then sign in with it.

3. After `--second-factor`, the panel asks for a new second factor before anything else. Choose **Use Touch ID or a
   passkey** or **Use an app on your phone**, save the recovery codes, and go on to Overview. Deployers and viewers, and
   everybody on a panel with `SOKMO_REQUIRE_TWO_FACTOR=false`, see **Settings, Security** instead and can go on without
   one.

The command also works while the panel's web server is stopped. The link needs a running panel.

## What happens

| When | What changes |
|---|---|
| The command runs | Nothing in the account. An earlier link stops working |
| The new password is saved | The password is new. Every session and every remembered browser of the account ends. With `--second-factor`, all passkeys, the authenticator app and the recovery codes are removed |

- A link works once, for 15 minutes. A new link, a new password or **Sign out everywhere** ends it earlier.
- Access tokens and connected apps go on working. The command says how many there are. Look at them under
  **Connections → AI clients** when you think that somebody else had the account.
- When somebody else is signed in to the panel in the browser that opens the link, saving signs them out there. The page
  says so before you save. Everybody else stays signed in, and no role changes.
- A person who is in no team can be helped as well. After the sign-in they can start a team or open an invitation.

## Who is told

- **The Diary** of each team of that person gets an entry when the link is made, and one when it is used.
- **An email** goes to the person and to the other owners of their teams when the link is used. It never has the link in
  it. A panel [without a mail server](mail.md) sends nothing, and the command says so.

If nobody in your team made the link, somebody else has root on the panel's server. Change who can reach that server
first, then the password of the account.

## When it does not work

- **No account has the email.** Run `sudo sokmo-rescue` without an email to see the owners.
- **More than one account has the email, only in other capital letters.** This can happen with accounts from an early
  version. Sokmo cannot tell which one you mean and makes no link. An owner can invite the person with another email.
- **"Another link was opened in this browser since."** One browser has one open link. Nothing was saved, and the page now
  shows the account of the newer link. Open the first link again for the first account.
- **`sokmo-rescue` is not found.** The panel is from before this command. Update it, or run the installer again.
- **The link does not open.** It has the address in `APP_URL` of `/home/sokmo-panel/panel/shared/.env`. The panel has to
  answer there.
