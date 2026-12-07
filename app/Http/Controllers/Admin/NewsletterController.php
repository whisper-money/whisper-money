<?php

namespace App\Http\Controllers\Admin;

use App\Enums\NewsletterStatus;
use App\Http\Controllers\Controller;
use App\Http\Requests\SaveNewsletterRequest;
use App\Http\Requests\SendNewsletterRequest;
use App\Models\Newsletter;
use App\Services\Newsletter\NewsletterService;
use App\Support\Admin\AdminNewsletterRow;
use App\Support\Admin\NewsletterStats;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Inertia\Inertia;
use Inertia\Response;

/**
 * Writing newsletters. Only a draft can be changed or deleted; a scheduled,
 * sending or sent one opens read-only. Sending lives in
 * {@see NewsletterDeliveryController}.
 */
class NewsletterController extends Controller
{
    public function __construct(private NewsletterService $newsletters) {}

    /**
     * Every newsletter, newest first, with a short count for the sent ones.
     */
    public function index(): Response
    {
        return Inertia::render('admin/newsletters/index', [
            'newsletters' => AdminNewsletterRow::query()
                ->get()
                ->map(AdminNewsletterRow::from(...))
                ->all(),
            'timezone' => SendNewsletterRequest::TIMEZONE,
        ]);
    }

    public function create(): Response
    {
        return $this->editor(null);
    }

    public function store(SaveNewsletterRequest $request): RedirectResponse
    {
        $newsletter = Newsletter::query()->create($request->validated());

        return to_route('admin.newsletters.show', $newsletter)->with('success', __('Draft saved.'));
    }

    /**
     * The editor for a draft; the read-only page, with its stats once it is
     * going out, for everything else.
     */
    public function show(Request $request, Newsletter $newsletter): Response
    {
        if ($newsletter->status->isEditable()) {
            return $this->editor($newsletter);
        }

        $isOut = in_array($newsletter->status, [NewsletterStatus::Sending, NewsletterStatus::Sent], true);

        return Inertia::render('admin/newsletters/show', [
            'newsletter' => AdminNewsletterRow::detail($newsletter),
            'previews' => $this->previews($newsletter, $request),
            'stats' => $isOut ? NewsletterStats::for($newsletter) : null,
            'timezone' => SendNewsletterRequest::TIMEZONE,
        ]);
    }

    /**
     * Saves only while the newsletter is still a draft, checked in the UPDATE
     * itself so a schedule or send that lands first is never overwritten.
     */
    public function update(SaveNewsletterRequest $request, Newsletter $newsletter): RedirectResponse
    {
        $updated = $this->drafts($newsletter)->update([...$request->validated(), 'updated_at' => now()]);

        if ($updated === 0) {
            return back()->with('error', __('Only a draft can be edited.'));
        }

        return back()->with('success', __('Draft saved.'));
    }

    public function destroy(Newsletter $newsletter): RedirectResponse
    {
        if ($this->drafts($newsletter)->delete() === 0) {
            return back()->with('error', __('Only a draft can be deleted.'));
        }

        return to_route('admin.newsletters.index')->with('success', __('Draft deleted.'));
    }

    /**
     * @return Builder<Newsletter>
     */
    private function drafts(Newsletter $newsletter): Builder
    {
        return Newsletter::query()
            ->whereKey($newsletter->getKey())
            ->where('status', NewsletterStatus::Draft);
    }

    private function editor(?Newsletter $newsletter): Response
    {
        return Inertia::render('admin/newsletters/edit', [
            'newsletter' => $newsletter ? AdminNewsletterRow::detail($newsletter) : null,
            'senders' => AdminNewsletterRow::senders(),
            'defaultSender' => config('mail.newsletter_default_sender'),
            'timezone' => SendNewsletterRequest::TIMEZONE,
            'confirmationWord' => SendNewsletterRequest::confirmationWord(),
            // Counted when the send dialog opens, not on every page load.
            'audience' => Inertia::optional(fn (): array => $this->newsletters->audienceCountByLocale()),
        ]);
    }

    /**
     * @return array<string, string>
     */
    private function previews(Newsletter $newsletter, Request $request): array
    {
        return collect(Newsletter::LOCALES)
            ->mapWithKeys(fn (string $locale): array => [$locale => $this->newsletters->renderHtml($newsletter, $locale, $request->user())])
            ->all();
    }
}
