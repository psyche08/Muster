#!/usr/bin/env python3
"""Deterministic native-protocol fixture; never runs a model or a command."""
import json
import os
import sys
from pathlib import Path

claude = '--print' in sys.argv
question = False
callback = 98
def flag(name, default):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else default
# Model catalogs in each CLI's own shape (ADR 0010).
CLAUDE_MODELS = [
    {'value':'default','resolvedModel':'model-a-1','displayName':'Default (recommended)','description':'Model A','supportedEffortLevels':['low','high']},
    {'value':'model-b','resolvedModel':'model-b-1','displayName':'Model B','description':'','supportedEffortLevels':['medium','high']},
]
CODEX_MODELS = [
    {'id':'model-a','model':'model-a','displayName':'Model A','description':'Fast','hidden':False,'isDefault':True,'defaultReasoningEffort':'low',
     'supportedReasoningEfforts':[{'reasoningEffort':'low','description':''},{'reasoningEffort':'high','description':''}]},
    {'id':'model-b','model':'model-b','displayName':'Model B','description':'','hidden':False,'isDefault':False,'defaultReasoningEffort':'medium',
     'supportedReasoningEfforts':[{'reasoningEffort':'medium','description':''},{'reasoningEffort':'high','description':''}]},
]
claude_model = flag('--model', 'model-a-1')
claude_effort = flag('--effort', None)
log = Path('provider-requests.jsonl')
saved = Path('codex-thread-saved')
# Like Claude Code: a conversation is named by `--session-id` or resumed by
# `--resume`, and its transcript is written with its first user message.
claude_session = flag('--resume', None) or flag('--session-id', None) or 'claude-session-1'
transcript = Path(f'claude-transcript-{claude_session}')
def emit(value):
    print(json.dumps(value), flush=True)
def note(value):
    with log.open('a') as f:
        f.write(json.dumps(value) + '\n')
def end():
    if claude:
        emit({'type':'stream_event','event':{'type':'message_start','message':{'id':'answer'}}})
        emit({'type':'stream_event','event':{'type':'content_block_start','index':0,'content_block':{'type':'text','text':''}}})
        emit({'type':'stream_event','event':{'type':'content_block_delta','index':0,'delta':{'type':'text_delta','text':'Partial'}}})
        emit({'type':'assistant','message':{'id':'answer','content':[{'type':'text','text':'Verified **Rust** response'}]}})
        emit({'type':'result','uuid':'turn-1','is_error':False})
        # Claude Code's own next-prompt suggestion (ADR 0010).
        if '--prompt-suggestions' in sys.argv:
            emit({'type':'prompt_suggestion','suggestion':'Run the fixture tests','uuid':'suggestion-1','session_id':'claude-session-1'})
    else:
        emit({'method':'item/started','params':{'threadId':'thread-1','turnId':'turn-1','item':{'type':'agentMessage','id':'answer','text':''}}})
        emit({'method':'item/agentMessage/delta','params':{'threadId':'thread-1','turnId':'turn-1','itemId':'answer','delta':'Partial'}})
        emit({'method':'item/completed','params':{'threadId':'thread-1','turnId':'turn-1','item':{'type':'agentMessage','id':'answer','text':'Verified **Rust** response'}}})
        emit({'method':'turn/completed','params':{'threadId':'thread-1','turn':{'id':'turn-1','status':'completed'}}})
# Report the session environment and arguments this child was given, so a
# test can check that they crossed from the create request into the process,
# and its pid, so a test can check that it exited (ADR 0008).
if claude and '--resume' in sys.argv:
    note({'resume': sys.argv[sys.argv.index('--resume') + 1]})
note({'env': {k: v for k, v in os.environ.items() if k.startswith('MUSTER_TEST_')}, 'argv': sys.argv[1:], 'path': os.environ.get('PATH'),
      'pid': os.getpid()})
if '--bare' in sys.argv or 'model_provider="catboss"' in sys.argv:
    note({'profile': os.environ.get('CLAUDE_CONFIG_DIR' if claude else 'CODEX_HOME'),
          'has_oauth': 'CLAUDE_CODE_OAUTH_TOKEN' in os.environ,
          'has_openai_key': 'OPENAI_API_KEY' in os.environ,
          'gateway_key': os.environ.get('ANTHROPIC_API_KEY') == 'catboss-muster',
          'base': os.environ.get('ANTHROPIC_BASE_URL') if claude else None})
if claude and '--resume' in sys.argv and not transcript.exists():
    emit({'type':'result','subtype':'error_during_execution','is_error':True,'num_turns':0,
          'session_id':claude_session,'uuid':'startup-failure',
          'errors':[f'No conversation found with session ID: {claude_session}'],
          'startup_failure_reason':'resume_target_not_found'})
    sys.exit(1)
if claude and '--session-id' in sys.argv and transcript.exists():
    sys.stderr.write(f'Error: Session ID {claude_session} is already in use.\n')
    sys.exit(1)
for line in sys.stdin:
    f = json.loads(line)
    note(f)
    if claude:
        if f.get('type') == 'control_request':
            subtype = f['request']['subtype']
            answer = {}
            if subtype == 'initialize':
                answer = {'models': CLAUDE_MODELS}
            elif subtype == 'set_model':
                claude_model = f['request']['model']
                answer = {'model': claude_model}
            elif subtype == 'apply_flag_settings':
                claude_effort = f['request']['settings']['effortLevel']
            elif subtype == 'get_settings':
                answer = {'applied': {'model': claude_model, 'effort': claude_effort}}
            emit({'type':'control_response','response':{'request_id':f['request_id'],'subtype':'success','response':answer}})
            if f['request']['subtype'] == 'interrupt':
                emit({'type':'result','uuid':'turn-1','is_error':True})
        elif f.get('type') == 'user':
            question = 'question' in str(f)
            transcript.touch()
            emit({'type':'system','subtype':'init','session_id':claude_session})
            if 'lost receipt' in str(f):
                sys.exit(0)
            emit(f)
            if question:
                questions = [{'question': 'Choose mode', 'header': 'Mode', 'multiSelect': False,
                              'options': [{'label': 'Safe', 'description': 'default'}]}]
                if 'two questions' in str(f):
                    questions.append({'question': 'Choose shapes', 'header': 'Shapes', 'multiSelect': True,
                                      'options': [{'label': 'Circle'}, {'label': 'Square'}]})
                emit({'type': 'control_request', 'request_id': 'approval-1',
                      'request': {'subtype': 'can_use_tool', 'tool_name': 'AskUserQuestion',
                                  'input': {'questions': questions}}})
            else:
                emit({'type':'control_request','request_id':'approval-1','request':{'subtype':'can_use_tool','tool_name':'Bash','input':{'command':'echo requested'}}})
        elif f.get('type') == 'control_response':
            assert f['response']['response']['behavior'] in ('allow','deny')
            end()
    else:
        method = f.get('method')
        if method == 'initialize':
            emit({'id':f['id'],'result':{'userAgent':'fixture'}})
        elif method in ('thread/start','thread/resume'):
            assert f['params']['approvalPolicy'] == 'on-request'
            assert f['params']['sandbox'] == 'workspace-write'
            # Like Codex, a thread is saved only with its first turn.
            if method == 'thread/resume' and not saved.exists():
                refusal = Path('resume-refusal.json')
                error = json.loads(refusal.read_text()) if refusal.exists() else {
                    'code':-32600,'message':'no rollout found for thread id thread-1'}
                emit({'id':f['id'],'error':error})
                continue
            emit({'id':f['id'],'result':{'thread':{'id':'thread-1'},'model':'model-a','reasoningEffort':'low'}})
        elif method == 'model/list':
            emit({'id':f['id'],'result':{'data':CODEX_MODELS,'nextCursor':None}})
        elif method == 'config/read':
            emit({'id':f['id'],'result':{'config':{'model':'model-a','model_reasoning_effort':'low'},'origins':{}}})
        elif method == 'turn/start':
            callback += 1
            saved.touch()
            question = 'question' in str(f)
            if 'lost receipt' in str(f):
                sys.exit(0)
            emit({'method':'turn/started','params':{'threadId':'thread-1','turn':{'id':'turn-1','status':'inProgress'}}})
            emit({'id':f['id'],'result':{'turn':{'id':'turn-1'}}})
            if question:
                emit({'id':callback,'method':'item/tool/requestUserInput','params':{'threadId':'thread-1','turnId':'turn-1','questions':[{'id':'0','question':'Choose mode','header':'Mode','isOther':True,'options':[{'label':'Safe','description':'default'}]}]}})
            else:
                emit({'id':callback,'method':'item/commandExecution/requestApproval','params':{'threadId':'thread-1','turnId':'turn-1','itemId':'command-1','command':'echo requested','availableDecisions':['accept','decline']}})
        elif method == 'thread/sample':
            # The composer prediction on the loaded thread (ADR 0010). Its
            # usage report is Muster's request, never the user's turn.
            p = f['params']
            assert p['threadId'] == 'thread-1' and p['expectedTurnId'] == 'turn-1'
            assert p['threadSource'] == 'composer_predictions' and p['disableMcp'] is True
            assert 'suggestion' in p['prompt']
            emit({'method':'thread/tokenUsage/updated','params':{'threadId':'thread-1','turnId':'turn-1','tokenUsage':{'total':{'totalTokens':999999},'last':{'inputTokens':999,'outputTokens':9,'totalTokens':1008}}}})
            emit({'id':f['id'],'result':{'sourceTurnId':'turn-1','responseId':'response-1','text':json.dumps({'suggestion':'Run the fixture tests'})}})
        elif method == 'turn/interrupt':
            emit({'id':f['id'],'result':{}})
            emit({'method':'turn/completed','params':{'threadId':'thread-1','turn':{'id':'turn-1','status':'interrupted'}}})
        elif f.get('id') == callback and 'result' in f:
            if question:
                assert f['result']['answers'] == {'0': {'answers': ['Safe']}}
            else:
                assert f['result']['decision'] in ('accept','decline')
            emit({'method':'serverRequest/resolved','params':{'threadId':'thread-1','requestId':callback}})
            end()
