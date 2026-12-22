#!/usr/bin/env python3
"""A minimal OpenAI Responses upstream for e2e runs (standard library only)."""

import json
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        length = int(self.headers.get("content-length", "0"))
        body = json.loads(self.rfile.read(length) or b"{}")
        if self.path.endswith("/messages"):
            self.messages(body)
            return
        if self.path.endswith("/chat/completions"):
            self.chat(body)
            return
        if ":generateContent" in self.path or ":streamGenerateContent" in self.path:
            self.gemini(body)
            return
        if self.server.status != 200:
            payload = json.dumps(
                {"error": {"message": "fake failure", "type": "server_error"}}
            ).encode()
            self.send_response(self.server.status)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        if body.get("stream"):
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.end_headers()
            item = {
                "id": "msg_fake",
                "type": "message",
                "role": "assistant",
                "status": "in_progress",
                "content": [],
            }
            created = int(time.time())
            created_response = {
                "id": "resp_fake",
                "object": "response",
                "created_at": created,
                "model": "remote",
                "status": "in_progress",
                "output": [],
                "usage": None,
            }
            completed_response = {
                "id": "resp_fake",
                "object": "response",
                "created_at": created,
                "model": "remote",
                "status": "completed",
                "output": [
                    {
                        "id": "msg_fake",
                        "type": "message",
                        "role": "assistant",
                        "status": "completed",
                        "content": [{"type": "output_text", "text": "pong", "annotations": []}],
                    }
                ],
                "usage": {
                    "input_tokens": 3,
                    "input_tokens_details": {"cached_tokens": 0},
                    "output_tokens": 1,
                    "output_tokens_details": {"reasoning_tokens": 0},
                    "total_tokens": 4,
                },
            }
            completed_item = {
                "id": "msg_fake",
                "type": "message",
                "role": "assistant",
                "status": "completed",
                "content": [{"type": "output_text", "text": "pong", "annotations": []}],
            }
            events = [
                "event: response.created\ndata: "
                + json.dumps({"type": "response.created", "sequence_number": 0, "response": created_response})
                + "\n\n",
                "event: response.output_item.added\ndata: "
                + json.dumps({"type": "response.output_item.added", "sequence_number": 1, "output_index": 0, "item": item})
                + "\n\n",
                "event: response.output_text.delta\ndata: "
                + json.dumps({"type": "response.output_text.delta", "sequence_number": 2, "item_id": "msg_fake", "output_index": 0, "content_index": 0, "delta": "pong"})
                + "\n\n",
                "event: response.output_text.done\ndata: "
                + json.dumps({"type": "response.output_text.done", "sequence_number": 3, "item_id": "msg_fake", "output_index": 0, "content_index": 0, "text": "pong"})
                + "\n\n",
                "event: response.output_item.done\ndata: "
                + json.dumps({"type": "response.output_item.done", "sequence_number": 4, "output_index": 0, "item": completed_item})
                + "\n\n",
                "event: response.completed\ndata: "
                + json.dumps({"type": "response.completed", "sequence_number": 5, "response": completed_response})
                + "\n\n",
            ]
            for event in events:
                self.wfile.write(event.encode())
                self.wfile.flush()
            return
        payload = json.dumps(
            {
                "id": "resp_fake",
                "object": "response",
                "created_at": int(time.time()),
                "model": "remote",
                "status": "completed",
                "output": [
                    {
                        "id": "msg_fake",
                        "type": "message",
                        "role": "assistant",
                        "status": "completed",
                        "content": [{"type": "output_text", "text": "pong", "annotations": []}],
                    }
                ],
                "usage": {
                    "input_tokens": 3,
                    "input_tokens_details": {"cached_tokens": 0},
                    "output_tokens": 1,
                    "output_tokens_details": {"reasoning_tokens": 0},
                    "total_tokens": 4,
                },
            }
        ).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def messages(self, body):
        """Anthropic Messages, both non-streaming and SSE."""
        if self.server.status != 200:
            payload = json.dumps(
                {"type": "error", "error": {"type": "api_error", "message": "fake failure"}}
            ).encode()
            self.send_response(self.server.status)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        text = {
            "id": "msg_fake",
            "type": "message",
            "role": "assistant",
            "model": body.get("model", "remote"),
            "content": [{"type": "text", "text": "pong"}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 3, "output_tokens": 1},
        }
        if body.get("stream"):
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.end_headers()
            events = [
                'event: message_start\ndata: {"type":"message_start","message":{"id":"msg_fake","type":"message","role":"assistant","model":"remote","content":[],"usage":{"input_tokens":3,"output_tokens":0}}}\n\n',
                'event: content_block_start\ndata: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}\n\n',
                'event: content_block_delta\ndata: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"pong"}}\n\n',
                'event: content_block_stop\ndata: {"type":"content_block_stop","index":0}\n\n',
                'event: message_delta\ndata: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}\n\n',
                'event: message_stop\ndata: {"type":"message_stop"}\n\n',
            ]
            for event in events:
                self.wfile.write(event.encode())
                self.wfile.flush()
            return
        payload = json.dumps(text).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def chat(self, body):
        """OpenAI Chat Completions, both non-streaming and SSE."""
        if self.server.status != 200:
            payload = json.dumps(
                {"error": {"message": "fake failure", "type": "server_error"}}
            ).encode()
            self.send_response(self.server.status)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        chunk = {
            "id": "chatcmpl_fake",
            "object": "chat.completion.chunk",
            "created": 0,
            "model": body.get("model", "remote"),
            "choices": [{"index": 0, "delta": {"content": "pong"}, "finish_reason": None}],
        }
        finish = {
            "id": "chatcmpl_fake",
            "object": "chat.completion.chunk",
            "created": 0,
            "model": body.get("model", "remote"),
            "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
        }
        if body.get("stream"):
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.end_headers()
            events = [
                "data: " + json.dumps(chunk) + "\n\n",
                "data: " + json.dumps(finish) + "\n\n",
            ]
            if body.get("stream_options", {}).get("include_usage"):
                events.append(
                    "data: "
                    + json.dumps(
                        {
                            "id": "chatcmpl_fake",
                            "object": "chat.completion.chunk",
                            "created": 0,
                            "model": body.get("model", "remote"),
                            "choices": [],
                            "usage": {
                                "prompt_tokens": 3,
                                "completion_tokens": 1,
                                "total_tokens": 4,
                            },
                        }
                    )
                    + "\n\n"
                )
            events.append("data: [DONE]\n\n")
            for event in events:
                self.wfile.write(event.encode())
                self.wfile.flush()
            return
        payload = json.dumps(
            {
                "id": "chatcmpl_fake",
                "object": "chat.completion",
                "created": 0,
                "model": body.get("model", "remote"),
                "choices": [
                    {
                        "index": 0,
                        "message": {"role": "assistant", "content": "pong"},
                        "finish_reason": "stop",
                    }
                ],
                "usage": {"prompt_tokens": 3, "completion_tokens": 1, "total_tokens": 4},
            }
        ).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def gemini(self, body):
        """Gemini generateContent, both non-streaming and SSE."""
        if self.server.status != 200:
            payload = json.dumps(
                {"error": {"code": self.server.status, "message": "fake failure", "status": "INTERNAL"}}
            ).encode()
            self.send_response(self.server.status)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        reply = {
            "candidates": [
                {
                    "content": {"role": "model", "parts": [{"text": "pong"}]},
                    "finishReason": "STOP",
                    "index": 0,
                }
            ],
            "usageMetadata": {
                "promptTokenCount": 3,
                "candidatesTokenCount": 1,
                "totalTokenCount": 4,
            },
        }
        if ":streamGenerateContent" in self.path or "alt=sse" in self.path:
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.end_headers()
            self.wfile.write(("data: " + json.dumps(reply) + "\n\n").encode())
            self.wfile.flush()
            return
        payload = json.dumps(reply).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def log_message(self, *args):
        pass


def main() -> None:
    port = int(sys.argv[1])
    status = int(sys.argv[2]) if len(sys.argv) > 2 else 200
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.status = status
    print(f"fake upstream on {port} status={status}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
