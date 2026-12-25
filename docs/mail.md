# Mail for the panel

A new panel cannot send email. Until you set it up, invitations show you a link to pass on, the new account is made without
a code by email, and an email channel on the **Notifications** page says **needs a mail server** and gets nothing. Slack, Discord, Telegram and webhooks work without
it, so start with one of those if you only want alerts.

Sokmo sends through [Resend](https://resend.com), a mail service with an API. There is no SMTP setting yet, so another
mail server cannot be used directly.

## Set it up

You need root on the panel's server.

1. In Resend, add your domain and the DNS records it shows, and wait until the domain is verified.
2. In Resend, create an API key that may send.
3. On the panel's server, open the panel's settings:

   ```bash
   sudo nano /home/sokmo-panel/panel/shared/.env
   ```

   Add these lines. The sender must be on the domain you verified:

   ```ini
   MAIL_MAILER=resend
   RESEND_API_KEY=re_your_key
   MAIL_FROM_ADDRESS=sokmo@example.com
   MAIL_FROM_NAME="Sokmo"
   ```

4. Restart the panel, so it reads them. Do it while nothing deploys:

   ```bash
   sudo systemctl restart sokmo-web sokmo-worker sokmo-maintenance sokmo-background
   ```

5. Open **Notifications**. "Needs a mail server" is gone. Press **Send test** on the email channel, or add one first, and
   look in the inbox.

| Setting | What it is | Without it |
|---|---|---|
| `MAIL_MAILER` | How email leaves the panel | `log`: nothing is sent |
| `RESEND_API_KEY` | The key from Resend | The panel counts as having no mail server |
| `MAIL_FROM_ADDRESS` | The sender | `hello@example.com`, which Resend refuses |
| `MAIL_FROM_NAME` | The sender's name | The panel's name |

## When a test fails

The channel shows the reason under **Last** or **Test**.

- **Not sent: this panel has no mail server.** `MAIL_MAILER` is not `resend`, the key is empty, or the panel was not
  restarted.
- **The mailer refused the email.** The rest of the line is Resend's answer. Most often the domain is not verified, the
  sender is on another domain, or the key was deleted. Sokmo tries again for a while by itself.
- **Sent, but nothing arrives.** Look in the spam folder, then in Resend's own list of emails.

Messages from before the panel had a mail server are not sent later. They stay in **Recent deliveries** as failed.

## What an email looks like

Every email has one light design that stays readable when a mail program turns its colours over, as Gmail does in dark mode.
Apple Mail gets its own dark colours. The small mark is a part of the email, so opening one asks no server for anything and
nobody learns when you read it. The same words go along as plain text.

The views are in `resources/views/mail`. `layout.html` is the frame and `parts.html` holds the title, the bars and the
button.
