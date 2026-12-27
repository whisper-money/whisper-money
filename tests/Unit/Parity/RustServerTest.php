<?php

use Tests\Support\Parity\ParityTarget;
use Tests\Support\Parity\RustServer;

/*
|--------------------------------------------------------------------------
| The Rust server each test process starts
|--------------------------------------------------------------------------
|
| `--parallel` workers each start a server on a port the OS called free, which another worker
| can take before the server binds it. The server that loses exits, and the one that won answers
| at its URL: the worker must not take that one for its own, which runs against another worker's
| database ("No user with ID" from `/_test/login-as`), and dies with the other worker.
|
*/

beforeEach(function () {
    if (ParityTarget::isRust()) {
        $this->markTestSkipped('Starts servers of its own: this process already runs one against Rust.');
    }

    $this->directory = sys_get_temp_dir().'/rust-server-test-'.uniqid();
    mkdir($this->directory);
    file_put_contents("{$this->directory}/router.php", '<?php header("Content-Type: application/json"); echo json_encode(["port" => $_SERVER["SERVER_PORT"]]);');
    // The first start leaves another server on its port and exits, as a server whose port was
    // taken does; the next one binds its port and says so, as `serve` does.
    file_put_contents("{$this->directory}/server", <<<'SH'
        #!/bin/sh
        if [ ! -f "$TEST_DIR/taken" ]; then
            php -S "127.0.0.1:$SERVER_PORT" "$TEST_DIR/router.php" >/dev/null 2>&1 &
            echo "$! $SERVER_PORT" > "$TEST_DIR/taken"
            sleep 1
            echo "Error: Address already in use (os error 98)"
            exit 1
        fi
        echo "Server running at \`http://127.0.0.1:$SERVER_PORT\`. Press Ctrl+C to stop."
        exec php -S "127.0.0.1:$SERVER_PORT" "$TEST_DIR/router.php"
        SH);
    chmod("{$this->directory}/server", 0755);
    putenv("PARITY_RUST_BINARY={$this->directory}/server");
});

afterEach(function () {
    if (! isset($this->directory)) {
        return;
    }

    putenv('PARITY_RUST_BINARY');
    (new ReflectionProperty(RustServer::class, 'running'))->getValue()?->stop();
    (new ReflectionProperty(RustServer::class, 'running'))->setValue(null, null);

    if (is_file("{$this->directory}/taken")) {
        [$squatter] = explode(' ', trim((string) file_get_contents("{$this->directory}/taken")));
        posix_kill((int) $squatter, SIGTERM);
    }

    array_map(unlink(...), glob("{$this->directory}/*"));
    rmdir($this->directory);
});

it('starts again on another port when another server took its own', function () {
    $server = RustServer::for(fn (): array => ['TEST_DIR' => $this->directory]);

    [, $takenPort] = explode(' ', trim((string) file_get_contents("{$this->directory}/taken")));
    $answer = json_decode((string) file_get_contents("{$server->url}/_test/health"), true);

    expect($server->url)->not->toBe("http://127.0.0.1:{$takenPort}")
        ->and($answer['port'])->toBe((string) parse_url($server->url, PHP_URL_PORT));
});
