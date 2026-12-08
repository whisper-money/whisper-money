<?php

use App\Services\Parity\Tests\CallFinder;
use App\Services\Parity\Tests\HelperFunctionIndex;
use App\Services\Parity\Tests\Suite;
use App\Services\Parity\Tests\TestClassifier;
use App\Services\Parity\Tests\TestFileScanner;
use App\Services\Parity\Tests\TestScope;

/**
 * Classifies every test of a PHP snippet written as a test file of $suite,
 * keyed by the test name without the file.
 *
 * @return array<string, array{class: string, reasons: list<string>}>
 */
function classifySnippet(string $code, Suite $suite = Suite::Feature): array
{
    $scanner = new TestFileScanner;
    $calls = new CallFinder;
    $helpers = new HelperFunctionIndex($calls);
    $ast = $scanner->parse($code);
    $helpers->add($ast);

    $classified = [];

    foreach ($scanner->tests("tests/{$suite->value}/SnippetTest.php", $suite, $ast) as $test) {
        $name = explode('::', $test->id, 2)[1];
        $classified[$name] = (new TestClassifier)->classify(new TestScope($suite, $calls->in($helpers->expand($test->scope))));
    }

    return $classified;
}

/**
 * @return array{class: string, reasons: list<string>}
 */
function classifyBody(string $body, Suite $suite = Suite::Feature): array
{
    return classifySnippet("<?php\nuse Illuminate\\Support\\Facades\\Http;\nuse Illuminate\\Support\\Facades\\Artisan;\nuse Illuminate\\Support\\Facades\\DB;\nuse Illuminate\\Support\\Facades\\Config;\nuse function Pest\\Laravel\\get;\nuse function Pest\\Laravel\\actingAs;\nit('x', function () {\n{$body}\n});\n", $suite)['it x'];
}

it('keeps a test that only makes requests portable, with no reasons', function (string $request) {
    expect(classifyBody($request))->toBe(['class' => 'portable', 'reasons' => []]);
})->with([
    'get' => ['$this->get("/accounts")->assertOk();'],
    'json after actingAs' => ['$this->actingAs($user)->postJson("/api/x", [])->assertCreated();'],
    'test() helper' => ['test()->withHeaders([])->delete("/x");'],
    'Pest\Laravel function' => ['get("/x")->assertOk();'],
    'Pest\Laravel chain' => ['actingAs($user)->put("/x");'],
]);

it('marks a Feature test that never makes a request in-process', function () {
    expect(classifyBody('$total = app(Calculator::class)->total(); collect([1])->get(0); $user->posts()->get();'))
        ->toBe(['class' => 'in-process', 'reasons' => ['no-http-call']]);
});

it('marks every Unit test in-process, without asking for a request', function () {
    expect(classifyBody('expect(1)->toBe(1);', Suite::Unit))
        ->toBe(['class' => 'in-process', 'reasons' => ['unit-suite']]);
});

it('keeps Browser tests portable', function () {
    expect(classifyBody('visit("/")->assertSee("Hi");', Suite::Browser))
        ->toBe(['class' => 'portable', 'reasons' => ['browser']]);
});

it('marks mocks and container swaps in-process', function (string $mock) {
    expect(classifyBody("\$this->get('/');\n{$mock}"))
        ->toBe(['class' => 'in-process', 'reasons' => ['mocks']]);
})->with([
    '$this->mock' => ['$this->mock(Foo::class);'],
    '$this->partialMock' => ['$this->partialMock(Foo::class);'],
    'test()->spy' => ['test()->spy(Foo::class);'],
    '$this->swap' => ['$this->swap(Foo::class, new Bar);'],
    'Mockery' => ['Mockery::mock(Foo::class);'],
    'facade shouldReceive' => ['Http::shouldReceive("get")->once();'],
    'app()->instance' => ['app()->instance(Foo::class, new Bar);'],
    '$this->app->bind' => ['$this->app->bind(Foo::class, Bar::class);'],
]);

it('marks artisan in-process even when the test also makes requests', function (string $artisan) {
    expect(classifyBody("\$this->get('/');\n{$artisan}"))
        ->toBe(['class' => 'in-process', 'reasons' => ['artisan']]);
})->with([
    '$this->artisan' => ['$this->artisan("foo:bar")->assertSuccessful();'],
    'Artisan::call' => ['Artisan::call("foo:bar");'],
]);

it('marks query counting in-process', function () {
    expect(classifyBody('DB::enableQueryLog(); $this->get("/");'))
        ->toBe(['class' => 'in-process', 'reasons' => ['query-count']]);
});

it('keeps tests using fakes, the clock or config overrides portable, naming the hook they need or that there is none', function (string $code, string $hook) {
    expect(classifyBody("\$this->get('/');\n{$code}"))
        ->toBe(['class' => 'portable', 'reasons' => [$hook]]);
})->with([
    'Http::fake' => ['Http::fake();', 'needs-hook:Http::fake'],
    'Queue::fake' => ['Illuminate\Support\Facades\Queue::fake();', 'needs-hook:Queue::fake'],
    'Mail::fake' => ['\Illuminate\Support\Facades\Mail::fake();', 'needs-hook:Mail::fake'],
    'Notification::fake' => ['Notification::fake();', 'needs-hook:Notification::fake'],
    'Event::fakeFor' => ['Event::fakeFor(fn () => null);', 'needs-hook:Event::fake'],
    'Bus::fake' => ['Bus::fake();', 'needs-hook:Bus::fake'],
    'Storage::fake' => ['Storage::fake("local");', 'no-hook:Storage::fake'],
    'Exceptions::fake' => ['Exceptions::fake();', 'no-hook:Exceptions::fake'],
    'travelTo' => ['$this->travelTo(now());', 'needs-hook:clock'],
    'freezeTime' => ['$this->freezeTime();', 'needs-hook:clock'],
    'Carbon::setTestNow' => ['Carbon\Carbon::setTestNow("2026-01-01");', 'needs-hook:clock'],
    'config([...])' => ['config(["app.name" => "x"]);', 'needs-hook:config'],
    'Config::set' => ['Config::set("app.name", "x");', 'needs-hook:config'],
]);

it('sets MCP harness tests apart from other tests without a request', function () {
    expect(classifyBody('WhisperMoneyServer::actingAs($user)->tool(ListAccounts::class)->assertOk();'))
        ->toBe(['class' => 'in-process', 'reasons' => ['mcp-harness', 'no-http-call']]);
});

it('reads the suite hooks tests/Pest.php registers, by suite', function () {
    $scanner = new TestFileScanner;
    $hooks = $scanner->suiteHooks($scanner->parse(<<<'PHP'
        <?php
        pest()->extend(TestCase::class)->use(RefreshDatabase::class)->in('Feature', 'Browser');
        pest()->beforeEach(function () { Http::fake(); })->in('Feature', 'Browser');
        pest()->afterEach(function () { config(['a' => 1]); })->in('Performance');
        PHP));

    expect(array_map(count(...), $hooks))->toBe(['Feature' => 1, 'Browser' => 1, 'Performance' => 1]);
});

it('does not count reading config as an override', function () {
    expect(classifyBody('$this->get(config("app.url"));'))
        ->toBe(['class' => 'portable', 'reasons' => []]);
});

it('lists every reason that fired, once and sorted, and lets in-process win', function () {
    expect(classifyBody('Http::fake(); Http::fake(); $this->mock(Foo::class); $this->travelTo(now());'))
        ->toBe(['class' => 'in-process', 'reasons' => ['mocks', 'needs-hook:Http::fake', 'needs-hook:clock', 'no-http-call']]);
});

it('applies the hooks of the file and of enclosing describes, and the helpers a test calls', function () {
    $classified = classifySnippet(<<<'PHP'
        <?php
        use Illuminate\Support\Facades\Http;

        function fetchPage(string $path) { return test()->actingAs(new User)->get($path); }
        function requestAccounts() { return fetchPage('/accounts'); }

        beforeEach(function () { Http::fake(); });

        it('uses a helper that makes the request', function () {
            requestAccounts()->assertOk();
        });

        describe('mocked', function () {
            beforeEach(function () { $this->mock(Foo::class); });

            test('inherits both hooks', function () {
                $this->get('/');
            });
        });

        test('outside the describe', function () {
            $this->get('/');
        });
        PHP);

    expect($classified)->toBe([
        'it uses a helper that makes the request' => ['class' => 'portable', 'reasons' => ['needs-hook:Http::fake']],
        'mocked > inherits both hooks' => ['class' => 'in-process', 'reasons' => ['mocks', 'needs-hook:Http::fake']],
        'outside the describe' => ['class' => 'portable', 'reasons' => ['needs-hook:Http::fake']],
    ]);
});

it('flags a test whose name is not a literal string', function () {
    $scanner = new TestFileScanner;
    $tests = $scanner->tests('tests/Feature/SnippetTest.php', Suite::Feature, $scanner->parse(<<<'PHP'
        <?php
        it('is '.'static', fn () => null);
        it(sprintf('is %s', 'dynamic'), fn () => null);
        PHP));

    expect(array_map(fn ($test) => [$test->id, $test->hasStaticName], $tests))->toBe([
        ['tests/Feature/SnippetTest.php::it is static', true],
        ['tests/Feature/SnippetTest.php::<dynamic name at line 3>', false],
    ]);
});
