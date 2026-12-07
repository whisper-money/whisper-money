<?php

namespace App\Mail;

use App\Jobs\SendNewsletterJob;
use App\Mail\Concerns\MarketingUnsubscribe;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;
use App\Models\User;
use Illuminate\Mail\Mailable;
use Illuminate\Mail\Mailables\Content;
use Illuminate\Mail\Mailables\Envelope;
use Illuminate\Mail\Mailables\Headers;
use Illuminate\Support\Facades\URL;

/**
 * One language version of a {@see Newsletter}, personalised for one reader.
 *
 * Not queued on its own: {@see SendNewsletterJob} sends it in the
 * foreground so it can read the SES message id off the sent message.
 *
 * `$user` is who `{name}` and the unsubscribe link are for. Without one (the
 * admin preview, a test send to a bare address) `{name}` takes the no-name
 * fallback and the footer keeps a placeholder link, so the preview still shows
 * it. `$recipient` is the row the send is tracked on, null for previews and
 * test sends.
 *
 * Narrows the `$user` that {@see MarketingUnsubscribe} declares: here it may
 * be null, and the unsubscribe half is only used when it is not.
 *
 * @property User|null $user
 */
class NewsletterMail extends Mailable
{
    use MarketingUnsubscribe;

    /** What `{name}` stands for in the newsletter's subject, preheader and body. */
    private const NAME_PLACEHOLDER = '{name}';

    public function __construct(
        public Newsletter $newsletter,
        string $locale,
        public ?User $user = null,
        public ?NewsletterRecipient $recipient = null,
    ) {
        $this->locale(Newsletter::localeFor($locale));
    }

    public function envelope(): Envelope
    {
        return new Envelope(
            from: $this->newsletter->fromAddress(),
            replyTo: [$this->newsletter->replyToAddress()],
            subject: $this->personalizePlainText($this->newsletter->subjectFor($this->locale)),
        );
    }

    public function headers(): Headers
    {
        return $this->user ? $this->marketingHeaders() : new Headers;
    }

    public function content(): Content
    {
        $preheader = $this->newsletter->preheaderFor($this->locale);

        return new Content(
            markdown: 'mail.newsletter',
            with: [
                'preheaderText' => $preheader === null ? null : $this->personalizePlainText($preheader),
                'body' => $this->personalizeMarkdown($this->newsletter->bodyFor($this->locale)),
                'unsubscribeUrl' => $this->user ? $this->marketingUnsubscribeUrl() : '#',
                'openPixelUrl' => $this->recipient
                    ? URL::signedRoute('newsletters.open', ['recipientId' => $this->recipient->id])
                    : null,
            ],
        );
    }

    /**
     * The trait's parameters, plus the recipient row when there is one, so an
     * unsubscribe from this copy is put down to this newsletter. It is part of
     * the signature, so it can't be edited into another reader's row.
     *
     * @return array<string, string>
     */
    protected function marketingUnsubscribeParameters(): array
    {
        $parameters = ['user' => (string) $this->user?->id];

        if ($this->recipient) {
            $parameters['recipient'] = $this->recipient->id;
        }

        return $parameters;
    }

    /**
     * For text that is escaped where it is printed (the subject header, the
     * preheader): the name goes in as it is.
     */
    private function personalizePlainText(string $text): string
    {
        $name = $this->readerName();

        return $name === null
            ? $this->withoutPlaceholder($text)
            : str_replace(self::NAME_PLACEHOLDER, $name, $text);
    }

    /**
     * For the Markdown body: every punctuation character of the name becomes
     * a numeric entity, which CommonMark prints back as that character but
     * never reads as syntax, so a name like `*[x](evil)*` or `<b>` stays
     * literal text instead of becoming a link or markup.
     */
    private function personalizeMarkdown(string $markdown): string
    {
        $name = $this->readerName();

        if ($name === null) {
            return $this->withoutPlaceholder($markdown);
        }

        $escaped = preg_replace_callback(
            '/[[:punct:]]/',
            fn (array $match): string => '&#'.ord($match[0]).';',
            $name,
        );

        return str_replace(self::NAME_PLACEHOLDER, (string) $escaped, $markdown);
    }

    /**
     * The no-name fallback, the same in both languages: the placeholder goes
     * together with the comma or space that tied it to the sentence, so
     * "Hola {name}," reads "Hola," and "Thanks, **{name}**." reads "Thanks.".
     */
    private function withoutPlaceholder(string $text): string
    {
        // The placeholder, with any bold or italic markers wrapped around it.
        $placeholder = '(?<em>[*_]{0,3})'.preg_quote(self::NAME_PLACEHOLDER, '/').'\\k<em>';

        return (string) preg_replace(
            ["/^([ \\t]*){$placeholder}[ \\t]*,?[ \\t]*/m", "/[ \\t]*,?[ \\t]*{$placeholder}/"],
            ['$1', ''],
            $text,
        );
    }

    /** The reader's name on one line, or null when there is none to use. */
    private function readerName(): ?string
    {
        $name = trim((string) preg_replace('/\s+/u', ' ', (string) $this->user?->name));

        return $name === '' ? null : $name;
    }
}
