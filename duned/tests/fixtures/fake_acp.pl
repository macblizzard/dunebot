#!/usr/bin/perl
# A fake ACP agent, for proving a turn without any real harness installed.
#
# It is deliberately a real subprocess speaking real newline-delimited JSON-RPC on stdin/stdout, and it
# calls back into the loopback MCP server the gateway handed it in `session/new`. That makes one
# integration test cover four things at once: framing, request/response correlation, the per-turn token
# being usable by the child, and a full prompt→updates→stopReason turn.
#
# It is **Perl, not Python**, on purpose: this suite has to run inside the Rust builder image, which
# carries /bin/sh, perl and the Rust toolchain and nothing else. `perl -MJSON::PP -MIO::Socket::INET`
# is the whole dependency list — both are core modules, so the fixture needs no install step and no
# network. (A POSIX shell script cannot do the job: the fake child has to POST JSON to the gateway's
# MCP server, and the image has no curl, wget or nc to do it with.)
#
# Protocol frames go to stdout and nothing else does (the gateway parses every line). Diagnostics go to
# stderr, where a real agent puts its logs.
#
# It is run as `opencode acp` (the integration tests install a shim on PATH), so `$ARGV[0]` is "acp"
# and is ignored.

use strict;
use warnings;
use JSON::PP ();
use IO::Socket::INET;
use POSIX ();
use Time::HiRes ();

my $PROTOCOL_VERSION = 1;
my $JSON = JSON::PP->new->utf8->canonical(0);

$| = 1;                     # frames are flushed as they are written
STDERR->autoflush(1);

# The integration tests drive one child three ways: a normal turn (the default), one that answers
# `session/cancel` (FAKE_ACP_MODE=hang), and one that dies mid-turn (FAKE_ACP_MODE=die). Two more
# exercise the reasoning stream: `thought` and `thought-only`. `busy` and `chatty` are the two long
# turns: `busy` keeps saying something for a while and then ends, `chatty` never stops. They exist to
# prove the host's clock measures **silence**, not the length of a turn.
my $MODE = defined $ENV{FAKE_ACP_MODE} ? lc($ENV{FAKE_ACP_MODE}) : 'turn';
$MODE =~ s/^\s+|\s+$//g;

# Stages a provider that dropped a session between two turns: a second prompt on the same session is
# refused. Off by default, so every existing test keeps the session it opened.
my $EXPIRE_REUSED = (($ENV{FAKE_ACP_EXPIRE_REUSED} // '0') eq '1') ? 1 : 0;

# Whether the prompt reply carries a `usage` block, the way a real agent reports what the model cost.
my $USAGE = (($ENV{FAKE_ACP_USAGE} // '0') eq '1') ? 1 : 0;

# FAKE_ACP_IMAGE=1 advertises picture support, so a test can prove what the gateway does with a
# driver that negotiates image blocks.
my $IMAGE = (($ENV{FAKE_ACP_IMAGE} // '0') eq '1') ? 1 : 0;

# FAKE_ACP_LOAD=1 advertises `loadSession` and answers `session/load` the way the protocol requires:
# the conversation is replayed as `session/update` notifications **before** the reply. The gateway
# must treat those frames as history, not as the next turn's words.
my $LOAD = (($ENV{FAKE_ACP_LOAD} // '0') eq '1') ? 1 : 0;

# Which harness's permission dialect `session/request_permission` is written in. Each names its own
# buttons — opencode/codex say `once`/`always`, omp says `allow-once`/`allow-always`, dsh says
# `approve`/`approve-always` — and a host that answers with a guessed token leaves the real prompt
# up. `reject-only` offers no allowance at all, so the host must ask instead of inventing consent.
my $PERMISSION = defined $ENV{FAKE_ACP_PERMISSION} ? lc($ENV{FAKE_ACP_PERMISSION}) : 'opencode';
$PERMISSION =~ s/^\s+|\s+$//g;

sub permission_options {
    return (
        { optionId => 'allow-once', name => 'Allow once', kind => 'allow_once' },
        { optionId => 'allow-always', name => 'Always allow', kind => 'allow_always' },
        { optionId => 'deny', name => 'Reject', kind => 'reject_once' },
    ) if $PERMISSION eq 'omp';
    return (
        { optionId => 'approve', name => 'Approve', kind => 'allow_once' },
        { optionId => 'approve-always', name => 'Always approve', kind => 'allow_always' },
        { optionId => 'reject', name => 'Reject', kind => 'reject_once' },
    ) if $PERMISSION eq 'dsh';
    return (
        { optionId => 'deny', name => 'Reject', kind => 'reject_once' },
    ) if $PERMISSION eq 'reject-only';
    return (
        { optionId => 'always', name => 'Always allow', kind => 'allow_always' },
        { optionId => 'once',   name => 'Allow once',   kind => 'allow_once' },
        { optionId => 'never',  name => 'Reject',       kind => 'reject_once' },
    );
}

# The env var name a test reads from: one *process* per line, when a test asked for it
# (`FAKE_ACP_SPAWN_LOG`). This is how "a warm turn must not spawn a second child" is proved from the
# outside: the file has one line per child the gateway started, so a test counts processes instead of
# timing them.
sub note {
    my ($line) = @_;
    my $path = $ENV{FAKE_ACP_SPAWN_LOG};
    return unless defined $path && length $path;
    if (open(my $handle, '>>', $path)) {
        print {$handle} $line;
        close $handle;
    } else {
        logf("could not write the spawn log: $!");
    }
}

sub note_spawn {
    note("$$ " . ($ARGV[0] // '') . "\n");
}

sub logf {
    my ($message) = @_;
    print STDERR "fake-acp: $message\n";
}

sub send_frame {
    my ($message) = @_;
    print $JSON->encode($message), "\n";
}

sub read_message {
    # Scalar context on purpose: `my ($line) = <STDIN>` is a **list** read, which returns every
    # remaining line and silently throws all but the first away.
    my $line = <STDIN>;
    return undef unless defined $line;
    $line =~ s/\r?\n\z//;
    return {} unless length $line;
    my $message = eval { $JSON->decode($line) };
    if (!$message) {
        my $clipped = substr($line, 0, 80);
        logf("ignoring a line that is not JSON: $clipped");
        return {};
    }
    return $message;
}

sub notify {
    my ($method, $params) = @_;
    send_frame({ jsonrpc => '2.0', method => $method, params => $params });
}

sub update {
    my ($session_id, $payload) = @_;
    notify('session/update', { sessionId => $session_id, update => $payload });
}

sub chunk {
    my ($session_id, $text) = @_;
    update($session_id, {
        sessionUpdate => 'agent_message_chunk',
        content => { type => 'text', text => $text },
    });
}

# The agent's internal reasoning: ACP's own `agent_thought_chunk`, a stream of its own. Shaped as
# opencode's adapter actually sends it — `{sessionUpdate, messageId, content}` — so the extra field
# proves an unmodelled key rides along without changing what the chunk *is*.
sub thought {
    my ($session_id, $text) = @_;
    update($session_id, {
        sessionUpdate => 'agent_thought_chunk',
        messageId => 'fake-thought-msg-1',
        content => { type => 'text', text => $text },
    });
}

# ---- MCP: one tools/call against the gateway's loopback server -------------------------------

# `http://127.0.0.1:PORT/mcp` → (host, port, path). The gateway only ever hands out a loopback URL.
sub parse_url {
    my ($url) = @_;
    my ($host, $port, $path) = $url =~ m{^http://([^/:]+):(\d+)(/.*)?$};
    return ($host, $port, $path // '/');
}

sub http_post {
    my ($url, $body, $headers, $timeout) = @_;
    my ($host, $port, $path) = parse_url($url);
    my $socket = IO::Socket::INET->new(
        PeerAddr => $host,
        PeerPort => $port,
        Proto    => 'tcp',
        Timeout  => $timeout,
    ) or die "connect to $host:$port: $!\n";

    my $request = "POST $path HTTP/1.1\r\nHost: $host:$port\r\n";
    $request .= "$_: $headers->{$_}\r\n" for sort keys %{$headers};
    $request .= 'Content-Length: ' . length($body) . "\r\n";
    $request .= "Connection: close\r\n\r\n" . $body;
    print {$socket} $request;

    my $raw = do { local $/; <$socket> };
    close $socket;
    my ($head, $payload) = split /\r?\n\r?\n/, ($raw // ''), 2;
    die "no HTTP response from the MCP server\n" unless defined $payload;
    if (defined $head && $head =~ /^HTTP\/\d\.\d\s+(\d{3})/) {
        my $status = $1;
        die "mcp http $status\n" if $status >= 400;
    }
    return $payload;
}

# The headers the gateway's session entry names, plus the two this fake needs to say what it is doing.
sub mcp_headers {
    my ($server) = @_;
    my %headers = (
        'Content-Type' => 'application/json',
        'Accept'       => 'application/json, text/event-stream',
    );
    for my $header (@{ $server->{headers} || [] }) {
        $headers{ $header->{name} } = $header->{value};
    }
    return \%headers;
}

# One `tools/call`. Returns the JSON-RPC `result`, or dies with the server's own error.
sub mcp_call {
    my ($server, $name, $arguments, $timeout) = @_;
    $timeout //= 10;
    my $body = $JSON->encode({
        jsonrpc => '2.0',
        id      => 1,
        method  => 'tools/call',
        params  => { name => $name, arguments => $arguments },
    });
    my $payload = http_post($server->{url}, $body, mcp_headers($server), $timeout);
    my $reply = eval { $JSON->decode($payload) };
    die "mcp: unparsable reply\n" unless $reply;
    die 'mcp error: ' . $JSON->encode($reply->{error}) . "\n" if exists $reply->{error};
    return $reply->{result};
}

sub mcp_text {
    my ($result) = @_;
    return 'mcp tool error: ' . $result->{content}[0]{text} if $result->{isError};
    return $result->{content}[0]{text};
}

# Read frames until the reply carrying `$wanted_id` arrives. Notifications are ignored; a closed
# stdin means the gateway gave up.
sub wait_for_response {
    my ($wanted_id) = @_;
    while (1) {
        my $message = read_message();
        return undef unless defined $message;
        next unless ref $message eq 'HASH';
        if (defined $message->{id} && !exists $message->{method}
            && $message->{id} eq $wanted_id) {
            return $message;
        }
    }
}

sub prompt_text {
    my ($params) = @_;
    my $text = '';
    for my $block (@{ $params->{prompt} || [] }) {
        $text .= ($block->{text} // '') if (($block->{type} // '') eq 'text');
    }
    return $text;
}

# The block types the frame actually carried, in order.
sub prompt_kinds {
    my ($params) = @_;
    return join(',', map { ($_->{type} // '?') } @{ $params->{prompt} || [] });
}

# The paths the fallback notice names: `- <name> at <path> (<mime>, <size> bytes)`.
sub attachment_paths {
    my ($text) = @_;
    my @paths;
    while ($text =~ /-\s+\S+\s+at\s+(\S+)\s+\(/g) {
        push @paths, $1;
    }
    return @paths;
}

sub prompt_result {
    my %result = (stopReason => $_[0] // 'end_turn');
    if ($USAGE) {
        # The numbers are fixed and deliberately not round, so a test can tell them from a token
        # count it might have derived: 120 in, 30 out, 150 total, and a cost only a real provider
        # would name.
        $result{usage} = {
            inputTokens  => 120,
            outputTokens => 30,
            totalTokens  => 150,
            cost         => 0.00042,
        };
    }
    return \%result;
}

# The ask_owner sequence: approve, deny, a secret, and one nobody answers.
#
# Each result is chunked back as agent text, so the integration test reads what the harness actually
# received. The secret path also proves the non-disclosure rule end to end: the chunk about the
# secret must never contain the value.
sub ask_owner_scenario {
    my ($session_id, $server) = @_;

    # 1. An approval the owner allows once.
    my $approval = mcp_call($server, 'ask_owner', {
        kind   => 'approval',
        prompt => 'delete the build directory',
    }, 30);
    chunk($session_id, 'ask1: ' . $approval->{content}[0]{text});

    # 2. A clarify the owner denies — a real answer, not a failure of the route.
    my $clarified = mcp_call($server, 'ask_owner', {
        kind    => 'clarify',
        prompt  => 'which database?',
        options => [ 'staging', 'production' ],
        detail  => 'the deploy is waiting',
    }, 30);
    chunk($session_id, 'ask2: ' . $clarified->{content}[0]{text});

    # 3. A secret the owner types. The result must be a handle, never the value.
    my $secret = mcp_call($server, 'ask_owner', {
        kind   => 'secret',
        prompt => 'the deploy needs the vault code',
    }, 30);
    chunk($session_id, 'ask3: ' . $secret->{content}[0]{text});
    my $parsed = eval { $JSON->decode($secret->{content}[0]{text}) };
    my $handle = ref $parsed eq 'HASH' ? $parsed->{handle} : undef;
    if (!$handle) {
        chunk($session_id, 'use1: no handle');
    } else {
        # Spending it runs one argv with the value in the environment. The child prints the value on
        # purpose: the gateway must redact it before the harness reads the result.
        my $spent = mcp_call($server, 'use_secret', {
            handle => $handle,
            argv   => [ 'sh', '-c', 'echo used:[$DUNE_OWNER_SECRET]' ],
        }, 30);
        chunk($session_id, 'use1: ' . $spent->{content}[0]{text});
        # A second spend must be refused.
        my $again = mcp_call($server, 'use_secret', {
            handle => $handle,
            argv   => [ 'sh', '-c', 'echo again' ],
        }, 30);
        chunk($session_id, 'use2: ' . $again->{content}[0]{text});
    }

    # 4. A request nobody answers: the gateway must refuse after its bounded wait.
    my $timed = mcp_call($server, 'ask_owner', {
        kind   => 'approval',
        prompt => 'this one hangs',
    }, 60);
    chunk($session_id, 'ask4: ' . $timed->{content}[0]{text});
}

sub handle_prompt {
    my ($message_id, $params, $state) = @_;
    my $session_id = $params->{sessionId};
    my $text = prompt_text($params);

    # The provider's session is gone by the time the next prompt arrives (an idle reclaim, a
    # restarted agent server). The first prompt on a session answers normally; a second prompt on
    # the *same* session is refused with the JSON-RPC error a real agent gives for a session it no
    # longer knows. The gateway's contract is that a send never fails because of it.
    if ($EXPIRE_REUSED && $state->{answered}{$session_id}) {
        logf("refusing a prompt on expired session $session_id");
        send_frame({
            jsonrpc => '2.0',
            id      => $message_id,
            error   => { code => -32002, message => "session not found: $session_id" },
        });
        return;
    }
    $state->{answered}{$session_id} = 1;
    $state->{prompts}++;

    # A long turn that keeps working. `busy` says something every FAKE_ACP_TICK seconds (default
    # 0.25) for FAKE_ACP_BUSY_SECS seconds (default 4) and then ends normally; `chatty` never stops.
    # The point is the *intervals*, not the total: the host's clock must restart on every frame, so
    # `busy` outlives a silence window several times over and still finishes, while `chatty` is what
    # the whole-turn ceiling exists for. (The real numbers this stands in for are a 600 s window and
    # a 25-minute turn; the test compresses the same rule into seconds so it can run in the suite.)
    if ($MODE eq 'busy' || $MODE eq 'chatty') {
        my $tick = defined $ENV{FAKE_ACP_TICK} ? $ENV{FAKE_ACP_TICK} + 0 : 0.25;
        my $run_for = $MODE eq 'chatty'
            ? 86_400
            : (defined $ENV{FAKE_ACP_BUSY_SECS} ? $ENV{FAKE_ACP_BUSY_SECS} + 0 : 4);
        my $started = Time::HiRes::time();
        my $ticks = 0;
        while (Time::HiRes::time() - $started < $run_for) {
            chunk($session_id, 'tick ' . (++$ticks));
            Time::HiRes::sleep($tick);
        }
        send_frame({ jsonrpc => '2.0', id => $message_id, result => prompt_result() });
        return;
    }

    # Reasoning and nothing else, then a normal end to the turn. A gateway that treats a text chunk
    # as the answer by default would publish this as the bot's reply.
    if ($MODE eq 'thought-only') {
        thought($session_id, 'THOUGHT-ONLY-1: the user says count to five.');
        thought($session_id, 'THOUGHT-ONLY-2: I will not answer, to prove reasoning is not promoted.');
        send_frame({ jsonrpc => '2.0', id => $message_id, result => prompt_result() });
        return;
    }

    # Reasoning, answer, a tool call, more reasoning, more answer, the result, one last thought: the
    # exact interleaving the leak came from, with a marker in every thought chunk so a test can say
    # "this text is nowhere in the reply".
    if ($MODE eq 'thought') {
        thought($session_id, 'THOUGHT-ONE: the user says count to five. ');
        chunk($session_id, '1, 2, ');
        update($session_id, {
            sessionUpdate => 'tool_call',
            toolCallId    => 'fake-thought-1',
            title         => 'fake count',
            kind          => 'read',
            status        => 'pending',
        });
        thought($session_id, 'THOUGHT-TWO: no tool was needed for this. ');
        chunk($session_id, '3, 4, 5');
        update($session_id, {
            sessionUpdate => 'tool_call_update',
            toolCallId    => 'fake-thought-1',
            status        => 'completed',
        });
        thought($session_id, 'THOUGHT-THREE: that is the whole answer.');
        send_frame({ jsonrpc => '2.0', id => $message_id, result => prompt_result() });
        return;
    }

    # A tool call that outlives the silence window and says nothing in between. The host must read a
    # call in flight as *work*: before it did, a long build or test run inside a turn was cancelled
    # as `harness_stalled` after the window, while the child was plainly working.
    # `FAKE_ACP_BUSY_SECS` is the length of the tool, so a test can put it far past the window.
    if ($MODE eq 'slowtool') {
        my $run_for = defined $ENV{FAKE_ACP_BUSY_SECS} ? $ENV{FAKE_ACP_BUSY_SECS} + 0 : 4;
        chunk($session_id, 'working: ');
        update($session_id, {
            sessionUpdate => 'tool_call',
            toolCallId    => 'fake-slow-1',
            title         => 'fake long build',
            kind          => 'execute',
            status        => 'in_progress',
        });
        Time::HiRes::sleep($run_for);
        update($session_id, {
            sessionUpdate => 'tool_call_update',
            toolCallId    => 'fake-slow-1',
            status        => 'completed',
        });
        chunk($session_id, 'done');
        send_frame({ jsonrpc => '2.0', id => $message_id, result => prompt_result() });
        return;
    }

    # `steer` stands in for omp's steering, probed against omp 19.4.3: a second `session/prompt` on a
    # session whose prompt is in flight makes the agent answer the *interrupted* prompt `cancelled`
    # and answer the correction separately. A gateway that only waits on the first reply records the
    # turn as the owner cancelled it, while the correction's reply is dropped.
    if ($MODE eq 'steer') {
        chunk($session_id, 'before steer');
        while (1) {
            my $message = read_message();
            if (!defined $message) {
                logf('stdin closed while waiting for a steer');
                POSIX::_exit(1);
            }
            next unless ref $message eq 'HASH' && %{$message};
            my $method = $message->{method} // '';
            if ($method eq 'session/prompt') {
                # What the correction itself carried, so a test can prove an attachment sent
                # mid-turn reached the model as a block instead of a line of text.
                chunk($session_id, 'steer blocks: ' . prompt_kinds($message->{params}));
                send_frame({
                    jsonrpc => '2.0',
                    id      => $message_id,
                    result  => prompt_result('cancelled'),
                });
                chunk($session_id, 'after steer');
                send_frame({
                    jsonrpc => '2.0',
                    id      => $message->{id},
                    result  => prompt_result(),
                });
                return;
            }
            next unless $method eq 'session/cancel';
            logf('cancelled while waiting for the steer');
            send_frame({
                jsonrpc => '2.0',
                id      => $message_id,
                result  => prompt_result('cancelled'),
            });
            return;
        }
    }

    chunk($session_id, 'fake: starting: ' . $text);
    # What actually arrived, so a test can prove the blocks reached the session/prompt frame: the
    # types in order, and for a picture its mime and the base64 length (never the data).
    chunk($session_id, 'blocks: ' . prompt_kinds($params));
    # How many `session/new` calls this child has seen, and how many prompts it has answered. A test
    # reads this to prove "the gateway kept its session" (new#1, prompt#2) rather than guessing from
    # a timer: a second `session/new` is the thing that must not happen between two turns.
    my $news = $state->{news} // 0;
    my $prompts = $state->{prompts} // 0;
    chunk($session_id, "session: new#$news prompt#$prompts");
    for my $block (@{ $params->{prompt} || [] }) {
        next unless (($block->{type} // '') eq 'image');
        my $mime = $block->{mimeType} // '?';
        my $length = length($block->{data} // '');
        chunk($session_id, "image: $mime $length b64chars");
    }

    # The worst behaviour a harness can have: a child that stops existing mid-turn. The FIRST turn
    # dies (a marker in the session's cwd proves it happened); a later turn runs normally, which is
    # how the route proves "the next send respawns".
    if ($MODE eq 'die') {
        my $cwd = $state->{cwd} // '.';
        my $marker = "$cwd/.died_once";
        if (!-e $marker) {
            if (open(my $out, '>', $marker)) {
                print {$out} "this child died here\n";
                close $out;
            }
            logf('dying mid-turn');
            POSIX::_exit(1);
        }
    }

    # One chunk, then nothing: the turn only ends when `session/cancel` arrives (answered with the
    # stopReason the protocol requires) or stdin closes. `hang-until-file` is the same until the
    # test drops `.release_hang` in the workspace, so turn one can be stopped and turn two can run.
    my $hang = $MODE eq 'hang'
        || ($MODE eq 'hang-until-file'
            && !-e (($state->{cwd} // '.') . "/.release_hang"));
    if ($hang) {
        while (1) {
            my $message = read_message();
            if (!defined $message) {
                logf('stdin closed mid-turn');
                POSIX::_exit(1);
            }
            next unless ref $message eq 'HASH';
            if (($message->{method} // '') eq 'session/cancel') {
                logf('cancelled');
                send_frame({
                    jsonrpc => '2.0',
                    id      => $message_id,
                    result  => prompt_result('cancelled'),
                });
                return;
            }
        }
    }

    # A non-text update, so the gateway has to pass an unmodelled shape through untouched.
    update($session_id, {
        sessionUpdate => 'tool_call',
        toolCallId    => 'fake-tool-1',
        title         => 'fake read',
        kind          => 'read',
        status        => 'pending',
    });

    my $server = @{ $state->{mcp} || [] } ? $state->{mcp}[0] : undef;
    if (!$server) {
        chunk($session_id, 'fake: no mcpServers in session/new');
    } else {
        my $ok = eval {
            chunk($session_id, 'time: ' . mcp_text(mcp_call($server, 'host_time', {})));
            chunk($session_id, 'bot: ' . mcp_text(mcp_call($server, 'bot_state', {})));
            chunk($session_id, 'note: ' . mcp_text(mcp_call($server, 'fs_read', { path => 'note.txt' })));
            # A traversal must be refused by the server, and the agent must be told so, not crashed.
            my $refused = mcp_call($server, 'fs_read', { path => '../bruno/workspace/secret.txt' });
            chunk($session_id, 'escape: ' . ($refused->{isError} ? 'refused' : 'ALLOWED'));
            # The text-fallback path: the notice named each attachment and its path, so the agent
            # reads it back in base64 mode, exactly as the notice tells it to.
            for my $path (attachment_paths($text)) {
                my $read = eval { mcp_call($server, 'fs_read', { path => $path, mode => 'base64' }) };
                if (!$read) {
                    chunk($session_id, "attached: $path failed: $@");
                    next;
                }
                my $payload = eval { $JSON->decode(mcp_text($read)) };
                if (!$payload) {
                    chunk($session_id, "attached: $path failed: unparsable");
                    next;
                }
                my @parts = split m{/}, $path;
                my $name = $parts[-1];
                my $length = length($payload->{base64} // '');
                chunk($session_id, "attached: $name base64len=$length");
            }
            1;
        };
        if (!$ok) {
            my $error = $@ || 'unknown error';
            $error =~ s/\s+\z//;
            chunk($session_id, "mcp failed: $error");
        }
    }

    # The ask_owner scenario only runs when the prompt asks for it, so the long-standing fake turn
    # above stays exactly what its integration test asserts.
    if (index($text, 'ASK_OWNER') >= 0) {
        my $ok = eval { ask_owner_scenario($session_id, $server); 1 };
        if (!$ok) {
            my $error = $@ || 'unknown error';
            $error =~ s/\s+\z//;
            chunk($session_id, "ask_owner failed: $error");
        }
    }

    # One permission request: the gateway (no UI attached) must answer it, or this blocks.
    send_frame({
        jsonrpc => '2.0',
        id      => 900,
        method  => 'session/request_permission',
        params  => {
            sessionId => $session_id,
            toolCall  => {
                toolCallId => 'fake-tool-1',
                title      => 'write note.txt',
                kind       => 'edit',
            },
            options => [ permission_options() ],
        },
    });
    my $answer = wait_for_response(900);
    my $outcome;
    if (!defined $answer) {
        $outcome = 'cancelled (no answer)';
    } else {
        my $result = $answer->{result} || {};
        my $o = $result->{outcome} || {};
        $outcome = $o->{optionId} // $o->{outcome} // '?';
    }
    chunk($session_id, 'permission: ' . $outcome);

    update($session_id, {
        sessionUpdate => 'tool_call_update',
        toolCallId    => 'fake-tool-1',
        status        => 'completed',
    });
    send_frame({ jsonrpc => '2.0', id => $message_id, result => prompt_result() });
}

sub main {
    my $state = { session => undef, mcp => undef, news => 0, prompts => 0, answered => {}, initialized => 0 };
    note_spawn();
    logf('ready');
    while (1) {
        my $message = read_message();
        if (!defined $message) {
            logf('stdin closed, exiting');
            return 0;
        }
        next unless ref $message eq 'HASH' && %{$message};
        my $method = $message->{method};
        my $message_id = $message->{id};
        # A response to something we sent. Only the permission answer is expected, and it is read
        # inline by wait_for_response; anything else is noise.
        next unless defined $method;

        if ($method eq 'initialize') {
            send_frame({
                jsonrpc => '2.0',
                id      => $message_id,
                result  => {
                    protocolVersion   => $PROTOCOL_VERSION,
                    agentCapabilities => {
                        loadSession        => ($LOAD ? JSON::PP::true : JSON::PP::false),
                        promptCapabilities => {
                            image           => ($IMAGE ? JSON::PP::true : JSON::PP::false),
                            audio           => JSON::PP::false,
                            embeddedContext => JSON::PP::false,
                        },
                        mcpCapabilities     => { http => JSON::PP::true, sse => JSON::PP::false },
                        # A capability this gateway does not model, to prove unknown fields are
                        # ignored rather than fatal.
                        sessionCapabilities => { list => {}, delete => {} },
                    },
                    authMethods => [],
                    agentInfo   => { name => 'fake-acp', version => '0.1.0' },
                },
            });
        } elsif ($method eq 'session/new') {
            my $params = $message->{params} || {};
            # `codex-acp` refuses this until the client has confirmed the handshake, and it validates
            # `systemPrompt` with a schema: a bare string content is `Invalid params (-32602)`. Both
            # refusals are real (probed against codex-acp 2.x), so a client that regresses either one
            # fails here rather than on the owner's screen.
            if (!$state->{initialized}) {
                send_frame({
                    jsonrpc => '2.0',
                    id      => $message_id,
                    error   => { code => -32002, message => "ACP connection must be initialized before 'session/new'" },
                });
                next;
            }
            my $system_prompt = $params->{systemPrompt};
            if (defined $system_prompt) {
                my $content = ref $system_prompt eq 'HASH' ? $system_prompt->{content} : undef;
                my $mode = ref $system_prompt eq 'HASH' ? ($system_prompt->{mode} // '') : '';
                if (ref $content ne 'ARRAY' || $mode ne 'append') {
                    send_frame({
                        jsonrpc => '2.0',
                        id      => $message_id,
                        error   => { code => -32602, message => 'Invalid params: systemPrompt requires append mode and an array of content blocks' },
                    });
                    next;
                }
            }
            $state->{news}++;
            $state->{mcp} = $params->{mcpServers} || [];
            $state->{cwd} = $params->{cwd};
            $state->{session} = 'fake-session-1';
            my $cwd = defined $params->{cwd} ? $params->{cwd} : 'undef';
            my $count = scalar @{ $state->{mcp} };
            logf("session/new cwd=$cwd mcp=$count");
            send_frame({
                jsonrpc => '2.0',
                id      => $message_id,
                result  => { sessionId => 'fake-session-1' },
            });
        } elsif ($method eq 'session/prompt') {
            handle_prompt($message_id, $message->{params} || {}, $state);
        } elsif ($method eq 'session/load') {
            my $params = $message->{params} || {};
            my $session_id = $params->{sessionId} // 'fake-session-1';
            $state->{session} = $session_id;
            $state->{mcp} = $params->{mcpServers} || [];
            $state->{cwd} = $params->{cwd};
            logf("session/load $session_id");
            note("$$ load $session_id\n");
            # ACP: the whole conversation is replayed first, and only then is the request answered.
            update($session_id, {
                sessionUpdate => 'user_message_chunk',
                content => { type => 'text', text => 'REPLAYED-USER' },
            });
            chunk($session_id, 'REPLAYED-ASSISTANT');
            send_frame({
                jsonrpc => '2.0',
                id      => $message_id,
                result  => { sessionId => $session_id },
            });
        } elsif ($method eq 'session/cancel') {
            logf('cancel requested');
        } elsif ($method eq 'notifications/initialized') {
            # The handshake confirmation. No reply: it is a notification.
            $state->{initialized} = 1;
            logf('initialized');
        } else {
            send_frame({
                jsonrpc => '2.0',
                id      => $message_id,
                error   => { code => -32601, message => "no such method: $method" },
            });
        }
    }
}

exit(main());
