import os
import socket
import sys


channel = socket.fromfd(0, socket.AF_UNIX, socket.SOCK_STREAM)
display = os.path.join(os.environ["XDG_RUNTIME_DIR"], sys.argv[1])


def connect():
    with socket.socket(socket.AF_UNIX) as client:
        client.connect(display)
        socket.send_fds(channel, [b"."], [client.fileno()])


connect()
job, master = os.forkpty()
if job:
    os.waitpid(job, 0)
else:
    while channel.recv(1):
        connect()
