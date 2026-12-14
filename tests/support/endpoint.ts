import { once } from 'node:events';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { text } from 'node:stream/consumers';

export class Endpoint {
  origin = '';
  requests: { method?: string; path?: string; body: string }[] = [];
  replies: { status: number; body: string }[] = [];
  server = createServer(async (req, res) => {
    this.requests.push({ method: req.method, path: req.url, body: await text(req) });
    const reply = this.replies.shift();
    res.writeHead(reply?.status ?? 500, { 'Content-Type': 'application/json' });
    res.end(reply?.body);
  });

  async start() {
    this.server.listen(0, '127.0.0.1');
    await once(this.server, 'listening');
    this.origin = 'http://127.0.0.1:' + (this.server.address() as AddressInfo).port;
  }

  close() {
    this.server.close();
    this.server.closeAllConnections();
  }
}
