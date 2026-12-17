import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';

const conversationUrl = new URL('../src/components/views/ConversationView.tsx', import.meta.url);
const swarmUrl = new URL('../src/components/workbench/SwarmVisualizer.tsx', import.meta.url);

// The assistant turn must read like the CLI transcript: process first, written result last.
test('assistant turn renders process above the written result', async () => {
  const source = await readFile(conversationUrl, 'utf8');
  const bubbleStart = source.indexOf('{/* Bubble or Error Alert Card');
  assert.ok(bubbleStart > 0, 'assistant bubble section is present');

  const thinking = source.indexOf('<ThinkingProcessCard');
  const toolCalls = source.indexOf('<ToolCallsCard');
  const images = source.indexOf('<WorkspaceMedia');

  assert.ok(thinking > 0 && thinking < bubbleStart, 'thinking process renders before the result');
  assert.ok(toolCalls > 0 && toolCalls < bubbleStart, 'tool activity renders before the result');
  assert.ok(images > 0 && images < bubbleStart, 'generated media renders before the result');

  const completeMarker = source.indexOf('Response complete');
  assert.ok(completeMarker > bubbleStart, 'completion status closes the turn');
});

// Streaming text must stay at the bottom of the transcript, not jump above pending process.
test('transcript keeps following the newest streaming content', async () => {
  const source = await readFile(conversationUrl, 'utf8');
  assert.match(source, /followLatest\.current = true/);
  assert.match(source, /transcript\.scrollTop = transcript\.scrollHeight/);
  assert.match(source, /if \(followLatest\.current\) scrollToLatest\(\)/);
});

// The swarm board is a live activity field: newest writing must appear at the bottom.
test('swarm activity board pins to the newest message', async () => {
  const source = await readFile(swarmUrl, 'utf8');
  assert.match(source, /const boardScrollRef = useRef<HTMLDivElement>\(null\)/);
  assert.match(source, /board\.scrollTop = board\.scrollHeight/);
  assert.match(source, /ref=\{boardScrollRef\}/);
  assert.match(source, /followBoardLatest\.current = scrollHeight - scrollTop - clientHeight < 48/);

  const listIndex = source.indexOf('const filteredMessages = useMemo');
  const followEffectIndex = source.indexOf('if (!followBoardLatest.current) return');
  assert.ok(listIndex > 0 && followEffectIndex > listIndex,
    'follow-latest effect runs after the filtered message list is defined');
});
