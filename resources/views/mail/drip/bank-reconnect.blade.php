<x-mail::message>
@if (count($connections) > 1)
# {{ __('Your banks have stopped syncing') }}
@else
# {{ __(':provider has stopped syncing', ['provider' => $connections[0]['providerName']]) }}
@endif

{{ __('Hi :name,', ['name' => $userName]) }}

@foreach ($connections as $connection)
@if ($connection['isExpired'])
{{ __('The permission you gave us to read :provider ran out on :date, and since then no new transactions have arrived from it.', ['provider' => $connection['providerName'], 'date' => $connection['brokenOn']]) }}
@else
{{ __(':provider stopped answering our requests on :date, and since then no new transactions have arrived from it.', ['provider' => $connection['providerName'], 'date' => $connection['brokenOn']]) }}
@endif

<x-mail::button :url="$connection['reconnectUrl']">
{{ $connection['reconnectsFromEmail'] ? __('Reconnect :provider', ['provider' => $connection['providerName']]) : __('Review :provider', ['provider' => $connection['providerName']]) }}
</x-mail::button>

@endforeach
{{ __('Your balances and reports are missing everything that happened since then. Reconnecting takes a couple of minutes, and the next sync brings in the transactions you missed, as far back as your bank allows.') }}

{{ __('If something is not working when you try, just reply to this email and we will help you.') }}

{{ __('Best,') }}<br>
{{ __('Álvaro & Víctor') }}<br>
{{ __('Founders of Whisper Money') }}
</x-mail::message>
