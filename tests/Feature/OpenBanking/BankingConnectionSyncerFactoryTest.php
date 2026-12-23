<?php

use App\Contracts\BankingConnectionSyncer;
use App\Enums\BankingProvider;
use App\Models\BankingConnection;
use App\Services\Banking\Sync\BankingConnectionSyncerFactory;
use App\Services\Banking\Sync\BinanceSyncer;
use App\Services\Banking\Sync\BitpandaSyncer;
use App\Services\Banking\Sync\CoinbaseSyncer;
use App\Services\Banking\Sync\EnableBankingSyncer;
use App\Services\Banking\Sync\IndexaCapitalSyncer;
use App\Services\Banking\Sync\InteractiveBrokersSyncer;
use App\Services\Banking\Sync\KrakenSyncer;
use App\Services\Banking\Sync\WiseSyncer;

dataset('providers', [
    'indexacapital' => [BankingProvider::IndexaCapital, IndexaCapitalSyncer::class],
    'binance' => [BankingProvider::Binance, BinanceSyncer::class],
    'wise' => [BankingProvider::Wise, WiseSyncer::class],
    'bitpanda' => [BankingProvider::Bitpanda, BitpandaSyncer::class],
    'kraken' => [BankingProvider::Kraken, KrakenSyncer::class],
    'coinbase' => [BankingProvider::Coinbase, CoinbaseSyncer::class],
    'interactivebrokers' => [BankingProvider::InteractiveBrokers, InteractiveBrokersSyncer::class],
    'enablebanking' => [BankingProvider::EnableBanking, EnableBankingSyncer::class],
]);

it('resolves the matching syncer for each provider', function (BankingProvider $provider, string $expected) {
    $connection = new BankingConnection(['provider' => $provider]);

    expect(app(BankingConnectionSyncerFactory::class)->make($connection))->toBeInstanceOf($expected);
})->with('providers');

it('covers every provider enum case', function () {
    foreach (BankingProvider::cases() as $provider) {
        $connection = new BankingConnection(['provider' => $provider]);

        expect(app(BankingConnectionSyncerFactory::class)->make($connection))
            ->toBeInstanceOf(BankingConnectionSyncer::class);
    }
});

it('only lets consent-based providers expire', function () {
    expect(app(EnableBankingSyncer::class)->expires())->toBeTrue()
        ->and(app(IndexaCapitalSyncer::class)->expires())->toBeFalse()
        ->and(app(BinanceSyncer::class)->expires())->toBeFalse()
        ->and(app(BitpandaSyncer::class)->expires())->toBeFalse()
        ->and(app(KrakenSyncer::class)->expires())->toBeFalse()
        ->and(app(CoinbaseSyncer::class)->expires())->toBeFalse()
        ->and(app(InteractiveBrokersSyncer::class)->expires())->toBeFalse()
        ->and(app(WiseSyncer::class)->expires())->toBeFalse();
});
