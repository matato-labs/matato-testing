@mcp
Feature: Replay MCP JSON-RPC messages over HTTP
  Scenario: Negotiate the protocol version
    Given the target returns 200 with JSON
      """
      {
        "jsonrpc":"2.0","id":1,
        "result":{"protocolVersion":"2025-06-18","capabilities":{},"serverInfo":{"name":"fixture","version":"1"}}
      }
      """
    When I replay these HTTP steps
      """
      [{
        "id":"initialize","description":"Initialize the MCP session.",
        "method":"POST","path":"/mcp","status":200,
        "headers":[["Accept","application/json, text/event-stream"]],
        "body":{
          "jsonrpc":"2.0","id":1,"method":"initialize",
          "params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}
        },
        "json":{"/id":1,"/result/protocolVersion":"2025-06-18"}
      }]
      """
    Then the run verdict is pass
    And the target receives this JSON body
      """
      {
        "jsonrpc":"2.0","id":1,"method":"initialize",
        "params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}
      }
      """
    And the target receives POST "/mcp"
