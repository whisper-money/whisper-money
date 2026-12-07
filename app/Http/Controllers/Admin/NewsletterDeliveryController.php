<?php

namespace App\Http\Controllers\Admin;

use App\Http\Controllers\Controller;
use App\Http\Requests\PreviewNewsletterRequest;
use App\Http\Requests\SendNewsletterRequest;
use App\Models\Newsletter;
use App\Services\Newsletter\NewsletterService;
use App\Support\Admin\NewsletterPreviews;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Validation\ValidationException;
use InvalidArgumentException;
use LogicException;
use Throwable;

/**
 * Everything that gets a newsletter out of the editor: the live preview, the
 * test send, sending or scheduling it, and taking a schedule back. The rules
 * on who can move where are {@see NewsletterService}'s; this only turns its
 * refusals into messages.
 */
class NewsletterDeliveryController extends Controller
{
    public function __construct(private NewsletterService $newsletters) {}

    /**
     * Both language versions of the unsaved draft, as the editor has it now.
     */
    public function preview(PreviewNewsletterRequest $request): JsonResponse
    {
        return response()->json(NewsletterPreviews::for(new Newsletter($request->validated())));
    }

    /**
     * The saved version, both languages, to the admin's own inbox.
     */
    public function test(Request $request, Newsletter $newsletter): RedirectResponse
    {
        try {
            $this->newsletters->sendTest($newsletter, $request->user());
        } catch (Throwable $exception) {
            // The mailer is called in the request: a refusal from it is a
            // message for the admin, not a 500 page.
            report($exception);

            return back()->with('error', __('Could not send the test: :reason', ['reason' => $exception->getMessage()]));
        }

        return back()->with('success', __('Test sent to :email (Spanish and English).', ['email' => $request->user()->email]));
    }

    public function send(SendNewsletterRequest $request, Newsletter $newsletter): RedirectResponse
    {
        try {
            if ($request->sendsNow()) {
                $this->newsletters->sendNow($newsletter);
            } else {
                $this->newsletters->schedule($newsletter, $request->scheduledAt());
            }
        } catch (InvalidArgumentException) {
            // Validated as future a moment ago, but the minute may have turned.
            throw ValidationException::withMessages(['scheduled_at' => __('Pick a time in the future.')]);
        } catch (LogicException) {
            return back()->with('error', __('Only a draft can be sent or scheduled.'));
        }

        return to_route('admin.newsletters.show', $newsletter)
            ->with('success', $request->sendsNow() ? __('Sending started.') : __('Newsletter scheduled.'));
    }

    public function unschedule(Newsletter $newsletter): RedirectResponse
    {
        try {
            $this->newsletters->unschedule($newsletter);
        } catch (LogicException) {
            return back()->with('error', __('It is no longer scheduled: it may already be going out.'));
        }

        return back()->with('success', __('Back to draft.'));
    }
}
