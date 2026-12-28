"""Forward one static response over the private process pipe."""
import http.client
import http.server
import sys
import threading

port = int(sys.argv[1])
with http.server.HTTPServer(("127.0.0.1", port), http.server.SimpleHTTPRequestHandler) as server:
    worker = threading.Thread(target=server.handle_request, daemon=True)
    worker.start()
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
    connection.request("GET", "/index.html")
    response = connection.getresponse()
    if response.status == 200:
        print(response.read(262145).hex(), flush=True)
    connection.close()
    worker.join(timeout=1)
