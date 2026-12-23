<x-mail::message>
# {{ __('Your :provider connection needs attention', ['provider' => $providerName]) }}

{{ __('Hi :name,', ['name' => $userName]) }}

{{ $whatHappened }}

@if ($reconnects)
{{ __('Reconnect it to resume automatic syncing.') }}

<x-mail::button :url="$actionUrl">
{{ __('Reconnect Account') }}
</x-mail::button>

{{ __('If the button does not work, open Connections in Whisper Money and reconnect :provider from there.', ['provider' => $providerName]) }}
@else
{{ __('To fix this, generate a new API token from your :provider account and update it in your connection settings.', ['provider' => $providerName]) }}

<x-mail::button :url="$actionUrl">
{{ __('Update Credentials') }}
</x-mail::button>
@endif

{{ __('Best,') }}<br>
{{ __('Álvaro & Víctor') }}<br>
{{ __('Founders of Whisper Money') }}
</x-mail::message>
