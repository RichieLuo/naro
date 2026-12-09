// DSH's ACP profile sends committed messages only. Supplement it with a
// process-local text preview; leave all canonical output and controls to ACP.
export const name = 'naro-live-text';

export function apply(ctx) {
  const attempts = new WeakMap();
  const send = (session, attempt, update) => {
    process.stdout.write(JSON.stringify({
      jsonrpc: '2.0',
      method: 'naro/deepseekLiveText',
      params: {sessionId: session.id, attemptId: attempt.id, ...update},
    }) + '\n');
  };

  ctx.on('agent/assistant-stream', ({agent, frame}) => {
    const session = agent.session;
    if (frame.type === 'start') {
      attempts.set(session, {id: frame.attemptId, turn: frame.turn, step: frame.step});
      return;
    }
    const attempt = attempts.get(session);
    if (!attempt || attempt.id !== frame.attemptId) return;
    if (frame.type === 'chunk' && frame.chunk.type === 'text-delta' && frame.chunk.text) {
      const first = !attempt.hasText;
      attempt.hasText = true;
      send(session, attempt, {type: 'delta', first, text: frame.chunk.text});
    } else if (frame.type === 'end') {
      if (attempt.hasText && !attempt.committed) send(session, attempt, {type: 'discard'});
      attempts.delete(session);
    }
  }, {global: true});

  ctx.on('session/event', (session, event) => {
    if (event.type !== 'assistant/message') return;
    const attempt = attempts.get(session);
    const {turn, step, message} = event.data;
    if (!attempt?.hasText || attempt.turn !== turn || attempt.step !== step ||
        !message.content.some(block => block.type === 'text' && block.text)) return;
    // The original ACP handler queues this message for delivery asynchronously.
    // This synchronous marker lets the client replace the right preview.
    attempt.committed = true;
    send(session, attempt, {type: 'commit', messageId: message.id});
  }, {global: true});
}
