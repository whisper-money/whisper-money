<?php

use App\Mail\Drip\WelcomeEmail;
use App\Mail\NewsletterMail;
use App\Mail\UpdateEmail;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;
use App\Models\User;
use App\Services\Newsletter\NewsletterService;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\URL;
use Illuminate\Testing\TestResponse;

const TRANSPARENT_GIF = 'R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7';

function trackedRecipient(): NewsletterRecipient
{
    return NewsletterRecipient::factory()->sent()->create();
}

function openPixelUrl(NewsletterRecipient $recipient): string
{
    return URL::signedRoute('newsletters.open', ['recipientId' => $recipient->id]);
}

function assertIsPixel(TestResponse $response): void
{
    $response->assertOk()
        ->assertHeader('Content-Type', 'image/gif')
        ->assertHeaderMissing('Set-Cookie');

    expect($response->getContent())->toBe(base64_decode(TRANSPARENT_GIF))
        ->and($response->headers->get('Cache-Control'))->toContain('no-store');
}

it('records the first open and counts every one after it', function (): void {
    $recipient = trackedRecipient();
    $firstOpen = Carbon::parse('2026-12-07 10:00:00');

    $this->travelTo($firstOpen);
    assertIsPixel($this->get(openPixelUrl($recipient)));

    $this->travelTo($firstOpen->copy()->addHour());
    assertIsPixel($this->get(openPixelUrl($recipient)));

    $recipient->refresh();

    expect($recipient->open_count)->toBe(2)
        ->and($recipient->opened_at->equalTo($firstOpen))->toBeTrue();
});

it('serves the pixel but records nothing for a tampered, unsigned or unknown link', function (): void {
    $recipient = trackedRecipient();
    $other = trackedRecipient();

    $tampered = str_replace($recipient->id, $other->id, openPixelUrl($recipient));
    $unknown = URL::signedRoute('newsletters.open', ['recipientId' => '00000000-0000-0000-0000-000000000000']);

    assertIsPixel($this->get($tampered));
    assertIsPixel($this->get(route('newsletters.open', ['recipientId' => $recipient->id])));
    assertIsPixel($this->get(openPixelUrl($recipient).'x'));
    assertIsPixel($this->get($unknown));
    assertIsPixel($this->get('/newsletters/open/not-a-uuid'));

    foreach ([$recipient, $other] as $row) {
        $row->refresh();
        expect($row->open_count)->toBe(0)->and($row->opened_at)->toBeNull();
    }
});

it('puts a signed pixel for the recipient at the bottom of a tracked copy', function (): void {
    $recipient = trackedRecipient();

    $html = (new NewsletterMail($recipient->newsletter, 'en', $recipient->user, $recipient))->render();

    expect($html)->toContain('src="'.e(openPixelUrl($recipient)).'"')
        ->toMatch('/<img src="[^"]*newsletters\/open\/[^"]*" width="1" height="1" alt=""/')
        ->and(strpos($html, 'newsletters/open'))->toBeLessThan(strpos($html, 'Stop receiving news and offers'));
});

it('leaves the pixel out of test sends and previews', function (): void {
    Mail::fake();
    $newsletter = Newsletter::factory()->create();
    $admin = User::factory()->create();

    app(NewsletterService::class)->sendTest($newsletter, $admin);
    app(NewsletterService::class)->sendTest($newsletter, 'someone@example.com');

    Mail::assertSent(NewsletterMail::class, function (NewsletterMail $mail): bool {
        expect($mail->render())->not->toContain('newsletters/open')
            ->and($mail->headers()->text['List-Unsubscribe'] ?? '')->not->toContain('recipient=');

        return true;
    });
    expect(app(NewsletterService::class)->renderHtml($newsletter, 'en', $admin))->not->toContain('newsletters/open');
});

it('names the recipient in a tracked copy\'s unsubscribe link and header', function (): void {
    $recipient = trackedRecipient();
    $mail = new NewsletterMail($recipient->newsletter, 'en', $recipient->user, $recipient);
    $expected = URL::signedRoute('marketing.unsubscribe', ['user' => $recipient->user_id, 'recipient' => $recipient->id]);

    expect($mail->headers()->text['List-Unsubscribe'])->toBe('<'.$expected.'>')
        ->and($mail->render())->toContain(e($expected));
});

it('records the newsletter unsubscribe from the footer link', function (): void {
    $recipient = trackedRecipient();
    $url = URL::signedRoute('marketing.unsubscribe', ['user' => $recipient->user_id, 'recipient' => $recipient->id]);

    $this->get($url)->assertOk()->assertSee('Product news and offers turned off', false);

    expect($recipient->fresh()->unsubscribed_at)->not->toBeNull()
        ->and($recipient->user->fresh()->wantsMarketingEmails())->toBeFalse();
});

it('records the newsletter unsubscribe from a one-click POST, keeping the first time', function (): void {
    $recipient = trackedRecipient();
    $url = URL::signedRoute('marketing.unsubscribe', ['user' => $recipient->user_id, 'recipient' => $recipient->id]);
    $first = Carbon::parse('2026-12-07 10:00:00');

    $this->travelTo($first);
    $this->post($url)->assertOk()->assertContent('');

    $this->travelTo($first->copy()->addDay());
    $this->post($url)->assertOk();

    expect($recipient->fresh()->unsubscribed_at->equalTo($first))->toBeTrue()
        ->and($recipient->user->fresh()->wantsMarketingEmails())->toBeFalse();
});

it('refuses a link whose recipient was edited', function (): void {
    $recipient = trackedRecipient();
    $other = NewsletterRecipient::factory()->sent()->create(['user_id' => $recipient->user_id]);
    $url = URL::signedRoute('marketing.unsubscribe', ['user' => $recipient->user_id, 'recipient' => $recipient->id]);

    $this->get(str_replace($recipient->id, $other->id, $url))->assertForbidden();

    expect($other->fresh()->unsubscribed_at)->toBeNull()
        ->and($recipient->user->fresh()->wantsMarketingEmails())->toBeTrue();
});

it('records nothing for a recipient row that belongs to someone else', function (): void {
    $user = User::factory()->create();
    $someoneElses = trackedRecipient();

    $this->get(URL::signedRoute('marketing.unsubscribe', ['user' => $user->id, 'recipient' => $someoneElses->id]))->assertOk();

    expect($someoneElses->fresh()->unsubscribed_at)->toBeNull()
        ->and($user->fresh()->wantsMarketingEmails())->toBeFalse();
});

it('keeps old newsletter links without a recipient working', function (): void {
    $recipient = trackedRecipient();

    $this->get(URL::signedRoute('marketing.unsubscribe', ['user' => $recipient->user_id]))->assertOk();

    expect($recipient->user->fresh()->wantsMarketingEmails())->toBeFalse()
        ->and($recipient->fresh()->unsubscribed_at)->toBeNull();
});

it('keeps the unsubscribe link of every other marketing email unchanged', function (): void {
    $user = User::factory()->create();
    $expected = '<'.URL::signedRoute('marketing.unsubscribe', ['user' => $user->id]).'>';

    expect((new WelcomeEmail($user))->headers()->text['List-Unsubscribe'])->toBe($expected)
        ->and((new UpdateEmail($user, 'mcp-launch-aug-2026'))->headers()->text['List-Unsubscribe'])->toBe($expected);
});
